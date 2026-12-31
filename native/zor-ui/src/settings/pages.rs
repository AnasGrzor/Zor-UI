//! The pages of settings.js, in the same order with the same labels and config keys.

use super::{
    form::{chip_w, Act, Fmt, Pen, Sl, ACT0, ROW_GAP},
    layout::{info, SIDES},
    registry, Load, Settings,
};
use crate::{
    conf, keymap,
    gfx::{alpha, ico, txt, Align, R},
    ui::{self, IconKind, LH},
};
use serde_json::{json, Value};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::OnceLock, time::SystemTime};

pub(super) struct WallpaperPreview {
    modified: SystemTime,
    image: tiny_skia::Pixmap,
}

/// Wallpaper crops the Coastal page keeps: day, night, clock, menu bar and Dock.
const COASTAL_PREVIEWS: usize = 5;
/// Wallpaper shown under the menu bar in its preview.
const MENU_PREVIEW_ROOM: f32 = 45.0;

pub(super) struct CoastalPreview {
    key: String,
    picture: Option<tiny_skia::Pixmap>,
    bundled: bool,
}

/// World clock cities: (time zone, name).
pub const CITIES: [(&str, &str); 20] = [
    ("Europe/London", "London"), ("Europe/Paris", "Paris"), ("Europe/Berlin", "Berlin"), ("Europe/Istanbul", "Istanbul"), ("Africa/Cairo", "Cairo"),
    ("Asia/Dubai", "Dubai"), ("Asia/Karachi", "Karachi"), ("Asia/Kolkata", "Delhi"), ("Asia/Dhaka", "Dhaka"), ("Asia/Bangkok", "Bangkok"),
    ("Asia/Singapore", "Singapore"), ("Asia/Shanghai", "Shanghai"), ("Asia/Tokyo", "Tokyo"), ("Asia/Seoul", "Seoul"), ("Australia/Sydney", "Sydney"),
    ("Pacific/Auckland", "Auckland"), ("America/New_York", "New York"), ("America/Chicago", "Chicago"), ("America/Los_Angeles", "Los Angeles"), ("America/Sao_Paulo", "Sao Paulo"),
];

/// Buddy colors: (hex, name). Empty keeps the character's own.
/// The visualizers the Settings preview can show.
#[derive(Clone, Copy)]
enum Viz { Island, Bar, Desktop }

/// Which visualizer a color setting paints (the shared color shows the bar).
fn viz_of(path: &str) -> Option<Viz> {
    match path { "island.eqColor" => Some(Viz::Island), "visualizer.barColor" | "visualizer.color" => Some(Viz::Bar), "visualizer.desktopColor" => Some(Viz::Desktop), _ => None }
}

/// Sample bars in `area` (they stand on its bottom edge), drawn with the code the real visualizer uses.
fn draw_viz_sample(c: &mut crate::gfx::Canvas, k: Viz, area: R, col: crate::gfx::Color) {
    match k {
        Viz::Island => crate::bar::draw_eq(c, area.x + (area.w - 15.0) / 2.0, area.y + area.h - 9.0, col, &crate::bar::EQ_SAMPLE),
        Viz::Bar => crate::bar::draw_viz(c, area.x + (area.w - 60.0) / 2.0, area.y + area.h - 22.0, col, &crate::viz::sample_levels(20)),
        Viz::Desktop => {
            let lv = crate::viz::sample_levels(28);
            let (bw, gp) = (area.w / lv.len() as f32 * 0.78, area.w / lv.len() as f32 * 0.22);
            for (j, v) in lv.iter().enumerate() {
                let (bh, cap) = crate::viz::bar_geometry(*v, (*v + 0.08).min(1.0), area.h);
                let x = area.x + j as f32 * (bw + gp);
                c.rect(R::new(x, area.y + area.h - bh, bw, bh), bw.min(4.0) / 2.0, alpha(col, 1.0 - 0.6 * bh / area.h));
                c.rect(R::new(x, area.y + area.h - cap, bw, 2.0), 0.0, col);
            }
        }
    }
}

/// The strip inside the color picker for config `path`: the visualizer it colors, in the color being picked.
/// `None` when the path is no visualizer color.
pub fn picker_strip(path: &str) -> Option<Box<dyn Fn(&mut crate::gfx::Canvas, R, crate::gfx::Color)>> {
    let k = viz_of(path)?;
    Some(Box::new(move |c, r, col| draw_viz_sample(c, k, R::new(r.x + 10.0, r.y + 6.0, r.w - 20.0, r.h - 12.0), col)))
}

const COLORS: [(&str, &str); 13] = [
    ("", "Character's own"), ("#16161D", "Black"), ("#F5F5F5", "White"), ("#B0B7C3", "Silver"), ("#D6303A", "Red"), ("#F48FB1", "Pink"), ("#F28C28", "Orange"),
    ("#F2D13A", "Yellow"), ("#4CAF50", "Green"), ("#26A69A", "Teal"), ("#4A7BE0", "Blue"), ("#8E5BD0", "Purple"), ("#6B4423", "Brown"),
];

const CLOCK_FORMATS: [&str; 7] = ["EEE, dd/MM '•' HH:mm", "HH:mm", "h:mm a", "EEE d MMM, HH:mm", "EEE d MMM, h:mm a", "dd/MM/yyyy HH:mm", "EEEE, d MMMM"];

static FONTS: OnceLock<Vec<String>> = OnceLock::new();

/// The category name of `PAGES[idx]`, for the header and search.
pub fn category_of_page(idx: usize) -> &'static str {
    registry::category_name(registry::PAGES[idx].cat)
}

/// Finds conflicting keybindings across all registered actions.
/// Returns a map of normalized key combo string -> list of action labels using it.
pub fn detect_key_conflicts(cfg: &conf::Config) -> HashMap<String, Vec<&'static str>> {
    let mut map: HashMap<String, Vec<&'static str>> = HashMap::new();
    for b in keymap::BINDS {
        for k in keymap::keys_of(cfg, b) {
            let norm = k.trim().to_lowercase();
            if !norm.is_empty() {
                map.entry(norm).or_default().push(b.label);
            }
        }
    }
    map.retain(|_, v| v.len() > 1);
    map
}
const SCHEMES: [(&str, &str, &str); 10] = [
    ("auto", "auto_awesome", "Auto"), ("content", "image", "Content"), ("expressive", "palette", "Expressive"),
    ("fidelity", "tonality", "Fidelity"), ("fruit-salad", "nutrition", "Fruit Salad"), ("monochrome", "contrast", "Monochrome"),
    ("neutral", "circle", "Neutral"), ("rainbow", "looks", "Rainbow"), ("tonal-spot", "radio_button_checked", "Tonal Spot"),
    ("vibrant", "flare", "Vibrant"),
];
const LEAGUES: [(&str, &str); 14] = [("esp.1", "LaLiga"), ("eng.1", "Premier League"), ("ita.1", "Serie A"), ("fra.1", "Ligue 1"), ("por.1", "Primeira Liga"),
    ("tur.1", "Süper Lig"), ("ned.1", "Eredivisie"), ("ger.1", "Bundesliga"), ("mex.1", "Liga MX"), ("arg.1", "Liga Profesional"),
    ("bra.1", "Brasileirão"), ("ksa.1", "Saudi Pro League"), ("uefa.champions", "Champions League"), ("uefa.europa", "Europa League")];
/// The macOS widget preview wraps after this many px (three rows of small widgets), and its space around them.
const WIDGET_PREVIEW_H: f32 = 524.0;
const WIDGET_PREVIEW_PAD: f32 = crate::tokens::SP_L;
pub const DESKTOP_WIDGETS: [(&str, &str); 19] = [("clock", "Clock"), ("weather", "Weather"), ("week", "Week"), ("greet", "Greeting"), ("media", "Media"),
    ("lyrics", "Lyrics"), ("cover", "Now playing"), ("image1", "Image 1"), ("image2", "Image 2"), ("image3", "Image 3"), ("sticker", "Sticker"),
    (crate::desk::IMAGE_CONVERTER, "Image converter"),
    ("calendar", "Calendar"), ("todo", "To do"), ("notes", "Notes"), ("timer", "Timer"), ("worldclock", "World clock"),
    ("resources", "Resources"), ("text", "Custom text")];
const IMAGE_SHAPES: [(&str, &str); 7] = [("cookie", "Cookie"), ("flower", "Flower"), ("clover", "Clover"), ("squircle", "Squircle"), ("circle", "Circle"), ("rounded", "Rounded"), ("square", "Square")];
/// Grid sizes ("<rows>x<cols>") for `desktop.sizes.<id>`; "" is the card's own size.
const CARD_SIZES: [(&str, &str); 9] = [("", "Default"), ("1x1", "1 × 1"), ("1x2", "1 × 2"), ("1x3", "1 × 3"), ("2x1", "2 × 1"), ("2x2", "2 × 2"),
    ("2x3", "2 × 3"), ("3x2", "3 × 2"), ("3x3", "3 × 3")];
/// The most remembered facts the Settings list shows; the rest are kept, just not listed.
const MEMORY_ROWS: usize = 30;

/// The line under a kept fact that says where it came from. A fact the user asked to keep has none.
fn source_label(source: Option<&str>) -> &'static str {
    match source {
        Some(crate::agent::memory::SOURCE_HEARD) => "Heard you say it",
        Some(crate::agent::memory::SOURCE_SEEN) => "A project you named",
        _ => "",
    }
}
const KEY_PROVIDERS: [(&str, &str); 8] = [("gemini", "Google Gemini"), ("anthropic", "Anthropic (Claude)"), ("openai", "OpenAI"), ("mistral", "Mistral"),
    ("openrouter", "OpenRouter"), ("elevenlabs", "ElevenLabs (voices)"), ("endpoint", "Custom voice endpoint"), ("wallhaven", "Wallhaven (for NSFW search)")];
const ISLAND_ACTIONS: [(&str, &str); 6] = [("panel", "Expand the island"), ("sidebar-left", "Left sidebar"), ("sidebar-right", "Right sidebar"),
    ("overview", "Overview"), ("play", "Play / pause"), ("none", "Nothing")];
/// LANGS in lib/tab-translate.js, without "auto".
const LANGS: [(&str, &str); 49] = [("af", "Afrikaans"), ("ar", "Arabic"), ("bn", "Bengali"), ("bg", "Bulgarian"), ("ca", "Catalan"), ("zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "Chinese (Traditional)"), ("hr", "Croatian"), ("cs", "Czech"), ("da", "Danish"), ("nl", "Dutch"), ("en", "English"), ("et", "Estonian"), ("fil", "Filipino"),
    ("fi", "Finnish"), ("fr", "French"), ("de", "German"), ("el", "Greek"), ("gu", "Gujarati"), ("he", "Hebrew"), ("hi", "Hindi"), ("hu", "Hungarian"), ("id", "Indonesian"),
    ("it", "Italian"), ("ja", "Japanese"), ("ko", "Korean"), ("lv", "Latvian"), ("lt", "Lithuanian"), ("ms", "Malay"), ("mr", "Marathi"), ("no", "Norwegian"), ("fa", "Persian"),
    ("pl", "Polish"), ("pt", "Portuguese"), ("pa", "Punjabi"), ("ro", "Romanian"), ("ru", "Russian"), ("sr", "Serbian"), ("sk", "Slovak"), ("es", "Spanish"), ("sw", "Swahili"),
    ("sv", "Swedish"), ("ta", "Tamil"), ("te", "Telugu"), ("th", "Thai"), ("tr", "Turkish"), ("uk", "Ukrainian"), ("ur", "Urdu"), ("vi", "Vietnamese")];

/// A speech model's line in the dropdown: its name, size on disk, and "download" when it isn't on this PC yet.
fn speech_option_label(name: &str, mb: u32, installed: bool) -> String {
    format!("{name} · {mb} MB{}", if installed { "" } else { " · download" })
}

fn opts(list: &[(&str, &str)]) -> Vec<(Value, String)> { list.iter().map(|(v, l)| (json!(v), l.to_string())).collect() }

/// The icon and name a contact's app is listed under. Any spelling of WhatsApp Web gets its own; unknown apps show as WhatsApp,
/// as they did before.
fn contact_app_label(app: &str) -> (&'static str, &'static str) {
    match app {
        "discord" => ("forum", "Discord"),
        "whatsappweb" | "whatsapp-web" | "whatsapp web" => ("language", "WhatsApp Web"),
        _ => ("chat", "WhatsApp"),
    }
}

/// The "Screen help model" choices: the sidebar's model first, then every model that can read images. One that can't is left
/// out, unless it is the one already chosen, so the picker never shows a blank.
fn screen_model_choices(models: &[(String, String)], current: &str) -> Vec<(Value, String)> {
    let mut v = vec![(json!(""), "Same as the sidebar's AI model".to_string())];
    v.extend(models.iter().filter(|(id, _)| id == current || crate::bridge::model_id_can_see(id)).map(|(id, name)| (json!(id), name.clone())));
    v
}
/// Fewest sections that get jump chips; a page with fewer fits on screen or nearly.
const JUMP_MIN: usize = 2;
fn shows_jump(sections: usize) -> bool { sections >= JUMP_MIN }

fn px(min: f64, max: f64, step: f64) -> Sl { Sl { min, max, step, fmt: Fmt::Px } }

/// Height of a scheduled-job row: a chip with `CHIP_EDGE_PAD` above and below.
const JOB_ROW_H: f32 = crate::tokens::CHIP_H + 2.0 * crate::tokens::CHIP_EDGE_PAD;

/// One scheduled job: its request and small line on the left, Pause or Resume and Cancel at the right end. Returns the row.
fn job_row(p: &mut Pen, l: &crate::agent::jobs::Listed, offset: i64) -> Option<R> {
    use crate::tokens::{SP_M, SP_S};
    let j = &l.job;
    let (pause, name) = if j.paused { ("Resume", "job-resume") } else { ("Pause", "job-pause") };
    let wc = chip_w(p.c, "Cancel", false);
    // the buttons and the gap between them, then SP_M between them and the text, as `Pen::left` leaves it
    let right = chip_w(p.c, pause, false) + SP_S + wc + SP_M;
    let (request, sub) = crate::agent::jobs::row_text(j, offset);
    let r = p.row_sub(JOB_ROW_H, "schedule", &sub, right)?;
    // the room `left` gives the label, as the row's own layout computes it
    let room = p.left_w("schedule", right);
    let label = fit_line(&request, room, |t| p.c.g.measure(t, txt(13.5, 400)).0);
    p.left(r, "schedule", &label, &sub, right);
    let id = l.key();
    p.chip_right(r, None, "Cancel", Act::Do("job-cancel", id.clone()));
    p.chip_right(R::new(r.x, r.y, r.w - wc - SP_S, r.h), None, pause, Act::Do(name, id));
    Some(r)
}

/// `s` cut to fit `w` px on one line, with "…" when it was cut. `width` measures a text. Pure, so a test can check it.
fn fit_line(s: &str, w: f32, width: impl Fn(&str) -> f32) -> String {
    if width(s) <= w { return s.to_string(); }
    let chars: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&format!("{}…", chars[..mid].iter().collect::<String>().trim_end())) <= w { lo = mid } else { hi = mid - 1 }
    }
    format!("{}…", chars[..lo].iter().collect::<String>().trim_end())
}

/// One tile of the wallpaper / preset galleries.
pub struct Tile { pub img: Option<PathBuf>, pub badge: String, pub title: String, pub sub: String, pub busy: bool, pub icon: &'static str, pub act: Act, pub current: bool, pub link: Option<String> }

impl Settings {
    pub fn page(&mut self, p: &mut Pen) {
        if self.query().is_empty() {
            let d = registry::def_of(self.current_page());
            p.title_cat(d.title, d.blurb, category_of_page(self.page));
            self.jump_chips(p);
            if shows_jump(self.sections.len()) {
                p.section_filter = self.section_tabs.get(&self.page)
                    .filter(|s| self.sections.contains(s))
                    .cloned().or_else(|| self.sections.first().cloned());
            }
            self.body(p);
            p.finish_section();
        } else { self.results(p) }
    }

    /// The current page's section titles, from a measuring pass over its body. The chips under the title need
    /// them before the page itself is measured, so they come from their own pass.
    pub fn section_names(&mut self, c: &mut crate::gfx::Canvas, cx: &crate::app::Ctx, w: f32) -> Vec<String> {
        let mut dry = Pen::new(c, cx, 0.0, 0.0, w, 0.0, 0.0);
        dry.dry = true;
        self.body(&mut dry);
        dry.heads.into_iter().map(|h| h.0).collect()
    }

    /// Section tabs under the page title. Only the selected section is laid out.
    fn jump_chips(&mut self, p: &mut Pen) {
        if !shows_jump(self.sections.len()) { return; }
        let selected = self.section_tabs.get(&self.page).filter(|s| self.sections.contains(s))
            .or_else(|| self.sections.first());
        let items = self.sections.iter().map(|s| (s.clone(), None, Some(s) == selected, Act::Do("section-tab", s.clone()))).collect();
        p.lead_gap(crate::tokens::JUMP_PAD);
        p.chips(items);
        p.lead_gap(crate::tokens::JUMP_PAD);
    }

    /// The page being shown.
    pub fn current_page(&self) -> registry::Page { registry::PAGES[self.page].page }

    /// Draws the body of the current page. No catch-all arm: a new `Page` must get its own.
    pub fn body(&mut self, p: &mut Pen) {
        use registry::Page;
        match self.current_page() {
            Page::Quick => self.quick(p, &conf::pack_dir().join("wallpaper.jpg")),
            Page::Keys => self.keys(p),
            Page::Wallpapers => self.wallpapers(p),
            Page::Presets => self.presets(p),
            Page::Bar => self.bar(p),
            Page::Coastal => self.coastal(p),
            Page::Widgets => self.widgets(p),
            Page::Island => self.island(p),
            Page::Sidebar => self.sidebar(p),
            Page::Buddies => self.buddies(p),
            Page::Contacts => self.contacts_page(p),
            Page::Commands => self.commands_page(p),
            Page::Creator => self.creator_page(p),
            Page::Voice => self.voice(p),
            Page::Services => self.services(p),
            Page::Usage => self.usage(p),
            Page::About => self.about(p),
        }
    }

    /// Add or remove agents beyond Claude Code, Codex and Gemini CLI: any tool whose hooks live in a Claude-style JSON file.
    /// The newest requests and how each ended: state, verdict and tool calls. Read through a cache, like the memory list.
    fn task_list(&mut self, p: &mut Pen) {
        let tasks = crate::agent::tasks::listing();
        if tasks.is_empty() { return; }
        p.note(&crate::agent::tasks::summary_line(&tasks), 12.0);
        for t in &tasks {
            let Some(r) = p.row(44.0) else { continue };
            let sub = format!("{} · {} · {} tool call(s)", t.status, if t.verdict.is_empty() { "—" } else { &t.verdict }, t.tool_calls);
            p.left(r, "history", &t.request, &sub, 40.0);
            // only a request that is still going can be cancelled
            if matches!(t.status.as_str(), "Planning" | "Running" | "WaitingApproval" | "Verifying") {
                let id = p.act(Act::Do("cancel-task", String::new()));
                ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 36.0, r.y + 4.0, 36.0, 36.0), id, "stop", IconKind::Plain, 20.0, false);
            }
        }
    }

    /// The facts the buddy keeps, newest first, each with a button to forget it. Read through a cache, so a repaint never opens the database.
    fn memory_list(&mut self, p: &mut Pen) {
        let facts = crate::agent::memory::listing();
        if facts.is_empty() {
            p.note("Nothing kept yet. Ask the buddy to remember something, like \"remember that my sister is called Lina\".", 12.0);
            return;
        }
        p.note(&format!("{} remembered. Delete any you don't want kept.", facts.len()), 12.0);
        for m in facts.iter().rev().take(MEMORY_ROWS) {
            let Some(r) = p.row(44.0) else { continue };
            p.left(r, "psychology", &m.text, source_label(m.source.as_deref()), 40.0);
            let id = p.act(Act::Do("forget-memory", m.id.to_string()));
            ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 36.0, r.y + 4.0, 36.0, 36.0), id, "delete", IconKind::Plain, 20.0, false);
        }
    }

    /// The scheduled jobs, each with Pause or Resume and Cancel. They act on any conversation: this is the owner's page. Read through a
    /// cache (`jobs::listing`), so a repaint never opens the database.
    fn job_rows(&mut self, p: &mut Pen) {
        let jobs = match crate::agent::jobs::listing() {
            Ok(j) => j,
            Err(_) => { p.note("Could not read the scheduled jobs.", 12.0); return; }
        };
        if jobs.is_empty() { p.note("No scheduled jobs.", 12.0); return; }
        let offset = crate::agent::jobs::local_offset();
        for l in &jobs { job_row(p, l, offset); }
    }

    fn custom_agents(&mut self, p: &mut Pen) {
        p.note("Your own agents. Give a name, its config folder under your user folder (like .myagent) and the hook file in it (like hooks.json). Zor UI adds its hooks there once the folder exists.", 12.0);
        for (key, ic, label, sub, ph) in [("agent-name", "badge", "Name", "Shown in the island", "My Agent"), ("agent-dir", "folder", "Config folder", "Under your user folder", ".myagent"), ("agent-file", "description", "Hook file", "Inside that folder", "hooks.json")] {
            if let Some(r) = p.row(44.0) {
                p.left(r, ic, label, sub, 240.0);
                self.field_ui(p, key, None, super::Kind::Plain, R::new(r.x + r.w - 240.0, r.y + 2.0, 240.0, 40.0), ph, 17.0, false);
            }
        }
        if let Some(r) = p.row(44.0) {
            p.left(r, "add_circle", "Add this agent", "", 80.0);
            p.chip_right(r, None, "Add", Act::Do("add-agent", String::new()));
        }
        for a in self.get(p.cx, "customAgents").as_array().cloned().unwrap_or_default() {
            let name = a["name"].as_str().unwrap_or("").to_string();
            let Some(r) = p.row(44.0) else { continue };
            p.left(r, "smart_toy", &name, &format!("{} / {}", a["dir"].as_str().unwrap_or(""), a["file"].as_str().unwrap_or("")), 40.0);
            let id = p.act(Act::Do("del-agent", name));
            ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 36.0, r.y + 4.0, 36.0, 36.0), id, "delete", IconKind::Plain, 20.0, false);
        }
    }

    /// The Contacts page: the people the buddy can message by voice.
    fn contacts_page(&mut self, p: &mut Pen) {
        p.h2("contacts", "People the buddy can message", "");
        p.card(|p| {
            self.contacts(p);
            p.note("Say \"message <name> saying ...\". The chat opens with the text ready and you press Enter to send. WhatsApp uses its app if it is installed, otherwise WhatsApp Web. Discord needs the user id (Developer Mode, right-click, Copy User ID).", 12.0);
        });
    }

    /// The people the buddy can message: one row each with edit and delete buttons, then the form that adds one or, after the
    /// pencil, saves changes to that one.
    fn contacts(&mut self, p: &mut Pen) {
        let list = self.garr(p.cx, "buddies.contacts");
        let editing = self.fields.get("contact-edit").map(|f| f.tb.text.clone()).unwrap_or_default();
        let people: Vec<(String, (String, String, String))> = list.into_iter().filter_map(|e| crate::assist::parse_contact(&e).map(|c| (e, c))).collect();
        if people.is_empty() { p.note("No contacts yet. Add one below, then say \"message <name> saying ...\".", 12.0); }
        for (entry, (name, app, value)) in people {
            let Some(r) = p.row(44.0) else { continue };
            let (ic, app_name) = contact_app_label(&app);
            p.left(r, ic, &name, &format!("{app_name}  \u{2022}  {value}"), 80.0);
            let id = p.act(Act::Do("edit-contact", entry.clone()));
            ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 76.0, r.y + 4.0, 36.0, 36.0), id, "edit", IconKind::Plain, 20.0, entry == editing); // filled while it is the one being edited
            let id = p.act(Act::Do("del-contact", entry));
            ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 36.0, r.y + 4.0, 36.0, 36.0), id, "delete", IconKind::Plain, 20.0, false);
        }
        if !editing.is_empty() {
            if let Some(r) = p.row(44.0) {
                let who = crate::assist::parse_contact(&editing).map(|c| c.0).unwrap_or_default();
                p.left(r, "edit", &format!("Editing {who}"), "Change anything below, then save", 100.0);
                p.chip_right(r, None, "Cancel", Act::Do("cancel-edit", String::new()));
            }
        }
        let app = match self.fields.get("contact-app").map(|f| f.tb.text.as_str()) { Some("discord") => "discord", Some("whatsappweb") => "whatsappweb", _ => "whatsapp" };
        if let Some(r) = p.row(44.0) {
            p.left(r, "person_add", "Name", "What you say to the buddy", 240.0);
            self.field_ui(p, "contact-name", None, super::Kind::Plain, R::new(r.x + r.w - 240.0, r.y + 2.0, 240.0, 40.0), "Ali", 17.0, false);
        }
        if let Some(r) = p.row(44.0) {
            p.left(r, "apps", "App", "", 340.0);
            let mut x = r.x + r.w - 340.0;
            for (key, label) in [("whatsapp", "WhatsApp"), ("whatsappweb", "WhatsApp Web"), ("discord", "Discord")] {
                let id = p.act(Act::Do("contact-app", key.into()));
                x += ui::chip(p.c, p.cx, x, r.y + 6.0, id, None, label, app == key).w + 8.0;
            }
        }
        let (sub, ph) = match app {
            "discord" => ("User id: Developer Mode, right-click, Copy User ID", "1234567890"),
            "whatsappweb" => ("Number with country code, opens in your browser", "+923001234567"),
            _ => ("Phone number with country code", "+923001234567"),
        };
        if let Some(r) = p.row(44.0) {
            p.left(r, "tag", if app == "discord" { "User id" } else { "Number" }, sub, 240.0);
            self.field_ui(p, "contact-value", None, super::Kind::Plain, R::new(r.x + r.w - 240.0, r.y + 2.0, 240.0, 40.0), ph, 17.0, false);
        }
        if let Some(r) = p.row(44.0) {
            let (ic, title, button) = if editing.is_empty() { ("add_circle", "Add this contact", "Add") } else { ("save", "Save changes", "Save") };
            p.left(r, ic, title, "", 80.0);
            p.chip_right(r, None, button, Act::Do("add-contact", String::new()));
        }
    }

    /// The Commands page: your own phrases that make the buddy do several things (`buddies.commands`).
    fn commands_page(&mut self, p: &mut Pen) {
        p.h2("commands", "Your own commands", "");
        p.card(|p| {
            self.commands(p);
            p.note("Say the words anywhere in a sentence, like \"hey buddy, it's game time\". Each step runs as if you said it, in order: \"open ...\", \"play ... on spotify\", \"search for ...\", \"message ... saying ...\", or anything you would ask the buddy. \"open last game\" starts the game you last played full screen.", 12.0);
        });
    }

    /// One row per command with edit and delete buttons, then the form that adds one or, after the pencil, saves that one.
    fn commands(&mut self, p: &mut Pen) {
        let list = self.garr(p.cx, "buddies.commands");
        let editing = self.fields.get("cmd-edit").map(|f| f.tb.text.clone()).unwrap_or_default();
        let cmds: Vec<(String, (String, Vec<String>))> = list.into_iter().filter_map(|e| crate::commands::parse_command(&e).map(|c| (e, c))).collect();
        if cmds.is_empty() { p.note("No commands yet. Add one below.", 12.0); }
        for (entry, (words, steps)) in cmds {
            let Some(r) = p.row(44.0) else { continue };
            p.left(r, "bolt", &words, &steps.join("  \u{2022}  "), 80.0);
            let id = p.act(Act::Do("edit-cmd", entry.clone()));
            ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 76.0, r.y + 4.0, 36.0, 36.0), id, "edit", IconKind::Plain, 20.0, entry == editing);
            let id = p.act(Act::Do("del-cmd", entry));
            ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 36.0, r.y + 4.0, 36.0, 36.0), id, "delete", IconKind::Plain, 20.0, false);
        }
        if !editing.is_empty() {
            if let Some(r) = p.row(44.0) {
                let words = crate::commands::parse_command(&editing).map(|c| c.0).unwrap_or_default();
                p.left(r, "edit", &format!("Editing {words}"), "Change anything below, then save", 100.0);
                p.chip_right(r, None, "Cancel", Act::Do("cancel-cmd", String::new()));
            }
        }
        if let Some(r) = p.row(44.0) {
            p.left(r, "record_voice_over", "When I say", "Words anywhere in what you say", 240.0);
            self.field_ui(p, "cmd-words", None, super::Kind::Plain, R::new(r.x + r.w - 240.0, r.y + 2.0, 240.0, 40.0), "game time", 17.0, false);
        }
        if let Some(r) = p.row(44.0) {
            let w = (r.w * 0.6).max(240.0);
            p.left(r, "list", "Do", "Steps, split by ;", w);
            self.field_ui(p, "cmd-steps", None, super::Kind::Plain, R::new(r.x + r.w - w, r.y + 2.0, w, 40.0), "play gaming playlist on spotify; open discord; open last game", 17.0, false);
        }
        if let Some(r) = p.row(44.0) {
            let (ic, title, button) = if editing.is_empty() { ("add_circle", "Add this command", "Add") } else { ("save", "Save changes", "Save") };
            p.left(r, ic, title, "", 80.0);
            p.chip_right(r, None, button, Act::Do("add-cmd", String::new()));
        }
    }

    /// The island version setting, live: each version's agent pill text, from the same functions the pill uses
    /// (bar::agent_pill_parts, bar::draw_scroll), with sample data (bar::island_version_sample). The chosen version is marked. The panel
    /// itself is not drawn here: it needs live data, so only the pill text differs in the preview.
    fn island_version_preview(&mut self, p: &mut Pen) {
        // title, pill, then one caption line (11 px text + 4 px) and 8 px under it
        const H: f32 = 28.0 + 24.0 + 6.0 + 11.0 * crate::ui::LH + 4.0 + 8.0;
        let Some(r) = p.row(H + 12.0) else { return };
        let selected = self.gs(p.cx, "island.version");
        let (label, tool, pct) = crate::bar::island_version_sample();
        let gap = 10.0;
        let w = (r.w - 24.0 - gap) / 2.0;
        // The pill is the same in both; they differ in the expanded panel, which needs a live session to draw,
        // so each box says in words what its version adds.
        for (i, (name, version, has)) in [("New island", "new", "Pill, session cards and permission prompts"), ("Current island", "current", "Pill only")].into_iter().enumerate() {
            let b = R::new(r.x + 12.0 + i as f32 * (w + gap), r.y + 6.0, w, H);
            p.c.rect(b, 12.0, p.col("surfaceContainer"));
            let title = if selected == version { p.col("primary") } else { p.col("onSurfaceVariant") };
            p.c.text(name, R::new(b.x + 10.0, b.y + 6.0, b.w - 20.0, 14.0), txt(11.0, 400), title, Align::Left);
            let pill = R::new(b.x + 10.0, b.y + 28.0, b.w - 20.0, 24.0);
            p.c.rect(pill, 12.0, p.col("secondaryContainer"));
            let (head, tool) = crate::bar::agent_pill_parts(label, tool, pct);
            let (f, fg) = (txt(13.0, 400), p.col("onSecondaryContainer"));
            let head_w = p.c.g.measure(&head, f).0.ceil();
            p.c.text(&head, R::new(pill.x + 12.0, pill.y, pill.w - 24.0, pill.h), f, fg, Align::Left);
            // the pill's 7 px gap between its texts; since 0 keeps the sample scrolling on the wall clock
            let tx = pill.x + 12.0 + head_w + 7.0;
            crate::bar::draw_scroll(p.c, &tool, R::new(tx, pill.y, (pill.x + pill.w - 12.0 - tx).max(0.0), pill.h), f, fg, 0.0);
            p.c.text(has, R::new(b.x + 10.0, pill.y + pill.h + 6.0, b.w - 20.0, 11.0 * crate::ui::LH + 4.0), txt(11.0, 400), p.col("onSurfaceVariant"), Align::Left);
        }
    }

    fn island(&mut self, p: &mut Pen) {
        let mac = crate::macos::on(&p.cx.cfg);
        p.h2("palette", "Appearance", "");
        p.card(|p| {
            self.sw(p, "island.visible", "Show Dynamic Island", "", "pill");
            if !self.gb(p.cx, "island.visible") { return; }
            if mac { self.sw(p, "desktop.coastalOptions.island", "Show in the macOS menu bar", "When off, agents, recordings, timers and songs show as menu bar icons", "toolbar"); }
            else { p.note("Choose the Island position in Bar & desktop > Bar layout.", 12.0); }
            self.seg(p, "island.shape", &[("pill", "Pill"), ("soft", "Rounded"), ("square", "Square")], "Shape", "rounded_corner");
            self.color(p, "island.tint", "Idle and media tint", "Reset to follow the desktop colors", "palette");
            self.slider(p, "island.opacity", "Background opacity", Sl { min: 0.0, max: 1.0, step: 0.05, fmt: Fmt::Pct }, "opacity");
            self.sw(p, "island.outline", "Show outline", "When the bar style draws an outline", "border_outer");
            self.island_capsule_preview(p, "media", &[(false, "Collapsed media"), (true, "Expanded media")]);
            self.slider(p, "island.textWidth", "Text width", px(80.0, 400.0, 10.0), "width");
            self.slider(p, "island.wideWidth", "Expanded text width", px(160.0, 600.0, 10.0), "width_wide");
        });
        p.h2("pill", "Activities", "");
        p.card(|p| {
            self.seg_sub(p, "island.version", &[("new", "New island"), ("current", "Current island")], "Island version", "Takes effect after you restart zor-ui", "swap_horiz");
            self.island_version_preview(p);
            self.sw(p, "island.notifications", "New notifications", "The app and title, for a few seconds", "notifications");
            self.num(p, "island.notifySeconds", "Notification seconds", 1, 30, "timer");
            self.sw(p, "island.volume", "Volume changes", "The new level, with a bar", "volume_up");
            self.sw(p, "island.mic", "Microphone mute", "When the mic is muted or turned back on", "mic");
            self.num(p, "island.osdSeconds", "Volume and mic seconds", 1, 10, "timer");
            self.sw(p, "island.privacy", "Mic and camera in use", "An orange or green dot while an app listens or films, and a note when one starts", "videocam");
            self.sw(p, "island.clipboardPeek", "Clipboard peek", "A short note in the island when you copy something; passwords are skipped", "content_copy");
            self.sw(p, "island.agents", "AI agents that need you", "A permission prompt or a question from Claude, Codex or any agent reporting to Zor UI", "smart_toy");
            self.sw(p, "autoTrackAgents", "Track coding agents automatically", "Adds hooks to Claude Code, Codex and Gemini CLI when found on this PC, and checks every 5 minutes", "radar");
            self.sw(p, "island.agentWorking", "AI agents at work", "The agent and its 5-hour usage, when nothing else is showing", "pending");
            self.sw(p, "island.recording", "Screen recording", "A red pill with the recording time", "screen_record");
            self.sw(p, "island.timer", "Timer and stopwatch", "Pomodoro countdown or stopwatch", "timer");
            self.sw(p, "island.media", "Now playing", "The song, with its cover and progress", "music_note");
        });
        p.h2("smart_toy", "Agents", "");
        p.card(|p| self.custom_agents(p));
        p.h2("music_note", "Media", "");
        p.card(|p| {
            self.seg(p, "island.mediaTitle", &[("auto", "Auto"), ("always", "Always"), ("expanded", "Expanded")], "Song title", "title");
            self.island_capsule_preview(p, "media", &[(false, "Collapsed media"), (true, "Expanded media")]);
            self.sw(p, "island.art", "Album art", "Otherwise a music note", "image");
            self.sw(p, "island.progress", "Progress ring", "Around the cover", "progress_activity");
            self.sw(p, "island.eq", "Equalizer", "Moving bars next to the song while it plays", "equalizer");
            if self.gb(p.cx, "island.eq") {
                self.color(p, "island.eqColor", "Equalizer color", "Reset to follow the visualizer color", "palette");
                self.viz_preview(p, &[Viz::Island]);
            }
            self.sw(p, "island.controls", "Controls on hover", "Previous, play / pause and next, with the artist", "play_pause");
            self.num(p, "island.trackSeconds", "Expand on a new song (seconds)", 0, 15, "expand");
            self.sw(p, "lyrics", "Synced lyrics", "From lrclib.net. Shows under the song here, in the expanded island, on the lyrics card and in the left sidebar", "lyrics");
        });
        p.h2("screen_record", "Recording", "");
        p.card(|p| {
            self.pick(p, "record.audio", crate::bridge::rec_audio::MODES.iter().map(|(k, v, _)| (json!(k), v.to_string())).collect(), "Record", "System sound is what your speakers play", "graphic_eq", 260.0);
            let mut mics = vec![(json!(""), "Windows default".to_string())];
            mics.extend(crate::assist::mics().into_iter().map(|m| (json!(m), m)));
            self.pick(p, "record.mic", mics, "Microphone", "Used when Record includes the microphone", "mic", 260.0);
            p.note("The sound is joined to the video when you stop, so stopping a long recording takes a few seconds.", 12.0);
        });
        p.h2("bedtime", "Idle", "");
        p.card(|p| {
            self.seg(p, "island.idle", &[("auto", "Auto"), ("time", "Time"), ("date", "Date"), ("weather", "Weather"), ("greeting", "Greeting"), ("none", "Nothing")], "Show", "pill");
            p.note("Auto picks the time, weather, or a greeting based on what the bar already shows.", 12.0);
            self.island_capsule_preview(p, "idle", &[(false, "Idle preview")]);
            self.sw(p, "island.status", "Status icons", "Muted speaker or mic, no network", "wifi_off");
        });
        p.h2("touch_app", "Actions", "");
        p.card(|p| {
            self.sw(p, "island.badges", "Badges for the rest", "Small icons for what else is going on; click one to show it", "more_horiz");
            self.sw(p, "island.animate", "Animate transitions", "Expand and fade as activities change", "animation");
            self.pick(p, "island.click", opts(&ISLAND_ACTIONS), "Click", "", "left_click", 190.0);
            self.pick(p, "island.rightClick", opts(&ISLAND_ACTIONS), "Right-click", "", "right_click", 190.0);
            self.pick(p, "island.scroll", opts(&[("volume", "Volume"), ("track", "Previous / next song"), ("none", "Nothing")]), "Scroll", "", "swipe_vertical", 190.0);
        });
        // a switch, an id and a sign-in: nothing here changes a look, so there is no preview
        p.h2("headset_mic", "Discord call", "");
        p.card(|p| {
            self.sw(p, "discordCall.enabled", "Show my Discord call", "First in the island, ahead of music. Its panel shows who is speaking, with mute, deafen and leave", "headset_mic");
            if !self.gb(p.cx, "discordCall.enabled") { return; }
            use crate::discord_call as call;
            self.text_ph(p, "discordCall.appId", "Application ID", "From General Information at discord.com/developers/applications", "tag", "17 to 20 digits");
            let (status, on) = (call::status(), call::signed_in());
            let (icon, label, arg) = if on { ("logout", "Sign out", "out") } else { ("login", "Connect", "in") };
            let w = chip_w(p.c, label, true) + 12.0;
            if let Some(r) = p.row_sub(44.0, "info", &status, w) {
                p.left(r, "info", "Discord", &status, w);
                p.chip_right(r, Some(icon), label, Act::Do("discord-call", arg.into()));
            }
            if !on {
                p.note(&format!("In your application on the Discord developer site: 1. OAuth2: add {} under Redirects and turn on Public Client. 2. App Testers: add your own account and accept the invite. Then press Connect here and Authorize in Discord.", call::REDIRECT), 12.0);
            }
        });
        p.h2("expand_content", "Panel", "");
        p.card(|p| {
            self.slider(p, "island.panelRadius", "Panel corner radius", px(2.0, 32.0, 1.0), "rounded_corner");
            p.lead_label("Panel preview");
            if let Some(r) = p.row(82.0) {
                let cx = self.island_preview_context(p.cx);
                let card = R::new(r.x + 12.0, r.y + 12.0, (r.w - 24.0).min(288.0), 56.0);
                let radius = crate::island::panel_radius(&cx.cfg);
                // the real glass needs a picture of the screen behind it, so the macOS look shows its solid colour
                if crate::macos::on(&cx.cfg) { p.c.rect(card, radius, crate::macos::look(cx).solid); } else { ui::panel_surface(p.c, cx, card, radius); }
                p.c.icon("music_note", R::new(card.x + 12.0, card.y, 28.0, card.h), ico(19.0, true), p.col("primary"));
                let sample = cx.media.as_ref().map_or("", |media| media.title.as_str());
                p.c.text(sample, R::new(card.x + 48.0, card.y, card.w - 60.0, card.h), txt(14.0, 550), if crate::macos::on(&cx.cfg) { crate::macos::look(cx).ink } else { p.col("onSurface") }, Align::Left);
            }
            self.sw(p, "island.panel.media", "Now playing", "Cover, progress and controls", "music_note");
            self.sw(p, "island.panel.lyrics", "Lyrics", "Under the song, when lyrics are on (Now playing, above)", "lyrics");
            self.sw(p, "island.panel.recording", "Screen recording", "A button that starts and stops it, and the time", "screen_record");
            self.sw(p, "island.panel.timer", "Timer and stopwatch", "Pause, resume and reset", "timer");
            self.sw(p, "island.panel.todo", "To-do list", "The same tasks as the right sidebar", "checklist");
            self.sw(p, "island.panel.clock", "Clock and weather", "When nothing else is going on", "schedule");
            self.sw(p, "island.panel.agents", "AI agents", "What each needs, and its usage limits", "smart_toy");
            self.sw(p, "island.panel.notifications", "Notifications", "The latest ones, with Clear all", "notifications");
            self.num(p, "island.panel.notifCount", "Notifications shown", 1, 10, "format_list_numbered");
            self.sw(p, "island.panel.clipboard", "Clipboard history", "Recent copies from Win+V; click one to copy it again", "content_paste");
            self.num(p, "island.panel.clipCount", "Clipboard items shown", 1, 10, "format_list_numbered");
        });
    }

    fn island_capsule_preview(&mut self, p: &mut Pen, activity: &'static str, states: &[(bool, &str)]) {
        const HEIGHT: f32 = 64.0;
        let Some(r) = p.row(HEIGHT * states.len() as f32 + 16.0) else { return };
        let cx = self.island_preview_context(p.cx);
        ui::card(p.c, cx, r, 12.0);
        let ink = p.col("onSurfaceVariant");
        for (i, &(hover, label)) in states.iter().enumerate() {
            let y = r.y + 8.0 + HEIGHT * i as f32;
            p.c.text(label, R::new(r.x + 12.0, y, r.w - 24.0, 20.0), txt(12.0, 400), ink, Align::Left);
            let area = R::new(r.x, y + 20.0, r.w, HEIGHT - 20.0);
            if activity == "idle" && cx.cfg.str("island.idle") == "none" {
                p.c.text("Hidden until an activity appears", area, txt(12.0, 400), ink, Align::Center);
            } else {
                crate::bar::island_preview(p.c, cx, area, activity, hover);
            }
        }
    }

    fn island_preview_context(&mut self, cx: &crate::app::Ctx) -> &crate::app::Ctx {
        const KEYS: &[&str] = &["shape", "tint", "opacity", "outline", "textWidth",
            "wideWidth", "idle", "status", "mediaTitle", "controls", "art", "progress", "eq", "eqColor", "panelRadius"];
        let mut cfg = cx.cfg.0.clone();
        for key in KEYS {
            cfg["island"][key] = self.preview_value(cx, &format!("island.{key}"));
        }
        let preview = self.island_preview_ctx.get_or_insert_with(|| {
            let mut demo = crate::app::Ctx::new(true);
            demo.motion = false;
            demo.media = Some(crate::bar::island_sample_media());
            demo.weather = Some(crate::desk::coastal::sample_weather());
            Box::new(demo)
        });
        preview.cfg = conf::Config(cfg);
        preview.theme = cx.theme.clone();
        preview
    }

    fn sidebar(&mut self, p: &mut Pen) {
        p.h2("translate", "Translator", "");
        p.card(|p| self.pick(p, "translator.target", LANGS.iter().map(|(k, v)| (json!(k), v.to_string())).collect(), "Translate into", "", "language", 260.0));
        p.h2("photo_library", "Anime & wallpapers", "");
        p.card(|p| {
            self.seg(p, "booru.source", &[("yandere", "yande.re"), ("konachan", "Konachan"), ("danbooru", "Danbooru"), ("wallhaven", "Wallhaven")], "Default source", "image_search");
            self.sw(p, "booru.allowNsfw", "Allow NSFW results", "Off by default. Applies to every source.", "explicit");
        });
        p.h2("sports_soccer", "Football", "");
        p.card(|p| {
            p.lead_label("Leagues to show (none selected = all)");
            let cur = self.garr(p.cx, "football.leagues");
            p.chips(LEAGUES.iter().map(|(id, n)| (n.to_string(), None, cur.iter().any(|c| c == id), Act::Do("league", id.to_string()))).collect());
        });
    }

    fn quick(&mut self, p: &mut Pen, wallpaper: &Path) {
        let (mode, scheme) = self.wallpaper_draft.as_ref().map(|d| (d.mode.clone(), d.scheme.clone())).unwrap_or_else(|| (self.info.mode.clone(), self.info.scheme.clone()));
        p.h2("wallpaper", "Wallpaper & colors", "");
        p.card(|p| {
            if let Some(r) = p.row(248.0) {
                let lw = ((r.w - 10.0) * 1.4 / 2.4).floor();
                let img = R::new(r.x, r.y, lw, r.h);
                p.c.rect(img, 23.0, p.col("surfaceContainer"));
                if let Some(preview) = self.wallpaper_preview(p.c.g, p.c.scale, wallpaper, img) {
                    p.c.clip_round(img, 23.0, |c| c.image(preview, img, 1.0));
                }
                if self.info.live {
                    let id = 0;
                    ui::chip(p.c, p.cx, img.x + 10.0, img.y + 10.0, id, Some("movie"), "Live wallpaper", false);
                }
                let by = img.y + img.h - 46.0;
                let bx = img.x + img.w - 10.0 - 36.0 * 3.0 - 12.0;
                for (i, (ic, kind, act)) in [("image", IconKind::Filled, Act::Do("wall", String::new())), ("shuffle", IconKind::Tonal, Act::Do("random-online", String::new())),
                    ("animated_images", IconKind::Tonal, Act::PageLink(registry::index_of(registry::Page::Wallpapers)))].into_iter().enumerate() {
                    let id = p.act(act);
                    ui::icon_btn(p.c, p.cx, R::new(bx + i as f32 * 42.0, by, 36.0, 36.0), id, ic, kind, 20.0, false);
                }
                let rx = r.x + lw + 10.0;
                let rw = r.w - lw - 10.0;
                let bw = (rw - 6.0) / 2.0;
                for (i, (v, ic, l)) in [("light", "light_mode", "Light"), ("dark", "dark_mode", "Dark")].into_iter().enumerate() {
                    let b = R::new(rx + i as f32 * (bw + 6.0), r.y, bw, 72.0);
                    let sel = mode == v;
                    p.c.rect(b, 23.0, p.col(if sel { "primaryContainer" } else { "surfaceContainer" }));
                    let id = p.act(Act::Do("mode", v.into()));
                    if p.c.hit(b, id) { p.c.rect(b, 23.0, alpha(p.col("onSurface"), 0.08)); }
                    let fg = p.col(if sel { "onPrimaryContainer" } else { "onSurface" });
                    p.c.icon(ic, R::new(b.x, b.y + 16.0, b.w, 20.0), ico(20.0, false), fg);
                    p.c.text(l, R::new(b.x, b.y + 40.0, b.w, 16.0), txt(12.0, 400), fg, Align::Center);
                }
                let sw_ = (rw - 12.0) / 3.0;
                for (i, (v, ic, l)) in SCHEMES.iter().take(9).enumerate() {
                    let b = R::new(rx + (i % 3) as f32 * (sw_ + 6.0), r.y + 80.0 + (i / 3) as f32 * 58.0, sw_, 52.0);
                    let sel = scheme == *v;
                    p.c.rect(b, 17.0, p.col(if sel { "primaryContainer" } else { "surfaceContainer" }));
                    let id = p.act(Act::Do("scheme", v.to_string()));
                    if p.c.hit(b, id) { p.c.rect(b, 17.0, alpha(p.col("onSurface"), 0.08)); }
                    let fg = p.col(if sel { "onPrimaryContainer" } else { "onSurface" });
                    p.c.icon(ic, R::new(b.x + 10.0, b.y + 8.0, 17.0, 17.0), ico(17.0, false), fg);
                    p.c.text(l, R::new(b.x + 10.0, b.y + 28.0, b.w - 14.0, 16.0), txt(11.5, 400), fg, Align::Left);
                }
            }
            if let Some(r) = p.row(40.0) {
                p.left(r, "colorize", "Theme from a color", "Keeps your wallpaper", 48.0 + 8.0 + 96.0 + 12.0 + 80.0);
                let ax = r.x + r.w - chip_w(p.c, "Apply", false);
                let id = p.act(Act::Do("seed", String::new()));
                ui::chip(p.c, p.cx, ax, r.y + 4.0, id, None, "Apply", false);
                let hex = self.fields.get("seed").map(|f| f.tb.text.clone()).unwrap_or_else(|| self.info.seed.clone());
                let fr = R::new(ax - 12.0 - 96.0, r.y + 2.0, 96.0, 36.0);
                // while the picker is open the field holds the picked colour, so it must not be reset from theme.json
                let init = self.picker.is_none().then(|| self.info.seed.clone());
                self.field_ui(p, "seed", init.as_deref(), super::Kind::Plain, fr, "#6750a4", 12.0, false);
                let col = conf::parse_hex(hex.trim()).unwrap_or(0xFF67_50A4);
                let sw = R::new(fr.x - 8.0 - 48.0, r.y + 2.0, 48.0, 36.0);
                p.c.rect(sw, 6.0, col);
                let id = p.act(Act::Do("picker", String::new()));
                if p.c.hit(sw, id) { p.c.rect(sw, 6.0, alpha(p.col("onSurface"), 0.12)); }
            }
            if !self.busy.is_empty() { p.spinner_block(); }
        });
        self.wallpaper_palettes(p);
        let merged = self.monitor_wallpapers(p);
        if let (false, Load::Ready(mons)) = (merged, &self.mons) {
            let mons = mons.clone();
            if !mons.is_empty() {
                p.h2("brightness_6", "Brightness", "");
                p.card(|p| for m in mons {
                    let (i, name) = m.split_once('|').unwrap_or(("0", ""));
                    self.slider(p, &format!("monitor.{i}"), name, Sl { min: 1.0, max: 100.0, step: 1.0, fmt: Fmt::PctInt }, "brightness_6");
                });
            }
        }
        p.h2("style", "Look & feel", "");
        p.card(|p| {
            self.slider(p, "transparency", "Bar & panel transparency", Sl { min: 0.0, max: 0.6, step: 0.02, fmt: Fmt::Pct }, "opacity");
            self.sw(p, "wallpaperTheme.adaptiveGlass", "Adapt glass to wallpaper", "Increase surface opacity where the wallpaper reduces text contrast", "contrast");
            self.sw(p, "wallpaperTheme.reducedMotion", "Reduce theme motion", "Apply colors immediately. Windows animation preferences are also respected", "animation");
            let fonts = FONTS.get_or_init(|| p.c.g.families());
            let mut opts = vec![(json!(""), "Default (Google Sans Flex)".to_string())];
            opts.extend(fonts.iter().map(|f| (json!(f), f.clone())));
            self.pick(p, "font.family", opts, "Font", "Every font installed on this PC", "font_download", 260.0);
            self.slider(p, "font.size", "Bar & desktop text size", Sl { min: 0.8, max: 1.3, step: 0.05, fmt: Fmt::Pct }, "format_size");
            self.slider(p, "font.weight", "Bar & desktop font thickness", Sl { min: -300.0, max: 300.0, step: 50.0, fmt: Fmt::Weight }, "format_bold");
            self.slider(p, "nightLight.kelvin", "Night light warmth", Sl { min: 2500.0, max: 6000.0, step: 100.0, fmt: Fmt::Kelvin }, "nightlight");
            self.sw(p, "syncLockScreen", "Use the wallpaper on the lock screen", "Windows may block this on managed PCs", "lock");
            self.sw(p, "runOnStartup", "Start Zor UI and GlazeWM at login", "Turn off to start them yourself. Takes effect at the next login", "power_settings_new");
        });
    }

    /// One card row per monitor: its picture drawn in that monitor's own shape inside a fixed area, its name, and
    /// buttons; then its brightness slider. The picture is the file the bridge cut with `focus_crop` and handed to
    /// Windows, so the preview can't differ from the real thing. False when there is nothing to show (one monitor),
    /// so the caller keeps the plain brightness list.
    fn monitor_wallpapers(&mut self, p: &mut Pen) -> bool {
        let Load::Ready(list) = &self.wmons else { return false };
        let list = list.clone();
        if list.len() < 2 { return false; }
        let bright: Vec<(String, String)> = match &self.mons { Load::Ready(m) => m.iter().filter_map(|s| s.split_once('|')).map(|(i, n)| (n.to_string(), i.to_string())).collect(), _ => vec![] };
        p.h2("desktop_windows", "Monitors", "");
        p.card(|p| {
            for m in &list {
                let (i, w, h) = (m["i"].as_u64().unwrap_or(0), m["w"].as_f64().unwrap_or(1920.0) as f32, m["h"].as_f64().unwrap_or(1080.0) as f32);
                let custom = m["custom"] == true;
                let name = m["name"].as_str().unwrap_or("").to_string();
                // the slider below must run even when this row is off screen (or in the measuring pass), or the card is measured short
                if let Some(r) = p.row(PREVIEW_H + 24.0) {
                let (bw, bh) = monitor_box(w, h);
                let b = R::new(r.x + 12.0 + (PREVIEW_W - bw) / 2.0, r.y + 12.0 + (PREVIEW_H - bh) / 2.0, bw, bh);
                p.c.rect(b, 10.0, p.col("surfaceContainer"));
                self.picture(p, std::path::Path::new(m["file"].as_str().unwrap_or("")), b, 10.0);
                let (title, sub) = monitor_caption(&name, i as usize, w as i32, h as i32, custom);
                let tx = r.x + 12.0 + PREVIEW_W + 20.0;
                let tw = r.w - (tx - r.x) - 12.0;
                let ty = r.y + (PREVIEW_H + 24.0 - 82.0) / 2.0;
                p.c.text(&title, R::new(tx, ty, tw, 22.0), txt(15.0, 500), p.col("onSurface"), Align::Left);
                p.c.text(&sub, R::new(tx, ty + 24.0, tw, 16.0), txt(12.0, 400), p.col("onSurfaceVariant"), Align::Left);
                let w1 = chip_w(p.c, "Choose", true);
                let a = p.act(Act::Do("mon-wall", i.to_string()));
                ui::chip(p.c, p.cx, tx, ty + 50.0, a, Some("folder_open"), "Choose", false);
                if custom {
                    let a = p.act(Act::Do("mon-clear", i.to_string()));
                    ui::chip(p.c, p.cx, tx + w1 + 12.0, ty + 50.0, a, Some("restart_alt"), "Use main", false);
                }
                }
                if let Some((_, bi)) = bright.iter().find(|(n, _)| *n == name) {
                    self.slider(p, &format!("monitor.{bi}"), "Brightness", Sl { min: 1.0, max: 100.0, step: 1.0, fmt: Fmt::PctInt }, "brightness_6");
                }
            }
            p.note("A picture that is not the shape of its monitor is cut to fit, keeping the busiest part.", 12.0);
        });
        true
    }

    fn wallpapers(&mut self, p: &mut Pen) {
        let Load::Ready(we) = &self.we else { return p.spinner_block() };
        let we = we.clone();
        if we["installed"] != true {
            p.h2("animated_images", "Wallpaper Engine", "");
            return p.card(|p| p.note("Wallpaper Engine wasn't found in your Steam libraries. Videos picked with Change wallpaper play in Lively instead (install it with install.ps1 -WithLively).", 14.0));
        }
        let list: Vec<Value> = match &self.we_list { Load::Ready(l) => l.clone(), _ => vec![] };
        let cur = we["current"].as_str().unwrap_or("").to_lowercase();
        let is_cur = |it: &Value| {
            let path = it["path"].as_str().unwrap_or("").to_lowercase();
            !cur.is_empty() && (cur == path || cur.starts_with(path.strip_suffix("project.json").unwrap_or(&path)))
        };
        let q = self.fields.get("we-q").map(|f| f.tb.text.to_lowercase()).unwrap_or_default();
        let wt = self.we_type.clone();
        let shown: Vec<&Value> = list.iter().filter(|it| (wt == "all" || it["type"] == wt.as_str())
            && (q.is_empty() || it["title"].as_str().unwrap_or("").to_lowercase().contains(&q)
                || it["tags"].as_array().is_some_and(|t| t.iter().any(|x| x.as_str().unwrap_or("").to_lowercase().contains(&q))))).collect();
        let mut types = vec!["all".to_string()];
        for it in &list { if let Some(t) = it["type"].as_str().filter(|t| !t.is_empty() && !types.contains(&t.to_string())) { types.push(t.into()); } }
        p.h2("animated_images", "Wallpaper Engine", "");
        let playing = if cur.is_empty() { "No live wallpaper from Zor UI".to_string() } else {
            format!("Playing: {}", list.iter().find(|i| is_cur(i)).and_then(|i| i["title"].as_str().map(String::from))
                .unwrap_or_else(|| { let c = we["current"].as_str().unwrap_or(""); c.rsplitn(3, '\\').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\\") }))
        };
        p.card(|p| {
            self.sw(p, "wallpaperEngine.follow", "Follow Wallpaper Engine", "Re-theme Zor UI when you change wallpaper in Wallpaper Engine or a playlist moves on", "sync");
            if let Some(r) = p.row(40.0) {
                let running = we["running"] == true;
                let w = chip_w(p.c, "Stop live wallpaper", true);
                p.left(r, if running { "play_circle" } else { "pause_circle" }, if running { "Running" } else { "Not running" }, &playing, w);
                p.chip_right(r, Some("stop"), "Stop live wallpaper", Act::Do("we-close", String::new()));
            }
        });
        p.card(|p| {
            if let Some(r) = p.row(40.0) {
                let widths: Vec<f32> = types.iter().map(|t| 28.0 + p.c.g.measure(&cap(t), txt(12.5, 400)).0.ceil()).collect();
                let total: f32 = widths.iter().sum::<f32>() + 2.0 * (types.len() as f32 - 1.0);
                let fr = R::new(r.x, r.y, (r.w - total - 12.0).max(80.0), 40.0);
                let ph = format!("Search {} wallpapers by name or tag", if matches!(self.we_list, Load::Ready(_)) { list.len().to_string() } else { String::new() });
                self.field_ui(p, "we-q", None, super::Kind::Plain, fr, &ph, 17.0, false);
                let mut x = r.x + r.w - total;
                let group = R::new(x, r.y + 2.0, total, 36.0);
                p.c.clip_round(group, 18.0, |c| {
                    for (t, w) in types.iter().zip(&widths) {
                        let b = R::new(x, r.y + 2.0, *w, 36.0);
                        let sel = *t == wt;
                        c.rect(b, 6.0, p.cx.theme.c(if sel { "primary" } else { "surfaceContainer" }));
                        let id = ACT0 + p.acts.len() as u32;
                        p.acts.push(Act::Do("we-type", t.clone()));
                        if c.hit(b, id) && !sel { c.rect(b, 6.0, alpha(p.cx.theme.c("onSurface"), 0.08)); }
                        c.text(&cap(t), R::new(b.x, b.y, b.w, b.h), txt(12.5, 400), p.cx.theme.c(if sel { "onPrimary" } else { "onSurface" }), Align::Center);
                        x += w + 2.0;
                    }
                });
            }
            if matches!(self.we_list, Load::Ready(_)) {
                let tiles: Vec<Tile> = shown.iter().take(120).map(|it| {
                    let id = it["id"].as_str().unwrap_or("").to_string();
                    let c = is_cur(it);
                    Tile { img: it["thumb"].as_str().filter(|t| !t.is_empty()).map(|t| conf::pack_dir().join(t)),
                        badge: it["type"].as_str().unwrap_or("").to_string(), title: it["title"].as_str().unwrap_or("").to_string(),
                        sub: format!("{}{}", if it["origin"] == "workshop" { "Workshop" } else { "My projects" },
                            match it["rating"].as_str() { Some(r) if !r.is_empty() && r != "Everyone" => format!(" · {r}"), _ => String::new() }),
                        busy: self.busy == id, icon: if c { "check" } else { "wallpaper" }, act: Act::Do("we-apply", id), current: c, link: None }
                }).collect();
                self.grid(p, tiles);
                if shown.len() > 120 { p.note(&format!("Showing 120 of {}. Search to narrow it down.", shown.len()), 14.0); }
            } else { p.spinner_block(); }
        });
    }

    fn presets(&mut self, p: &mut Pen) {
        p.h2("bookmark", "Your presets", "");
        p.card(|p| {
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Save", false);
                p.left(r, "add_circle", "Save current setup", "Wallpaper, colors, bar and widget options", 220.0 + 12.0 + w);
                p.chip_right(r, None, "Save", Act::Do("save-preset", String::new()));
                self.field_ui(p, "save-name", None, super::Kind::Plain, R::new(r.x + r.w - w - 12.0 - 220.0, r.y, 220.0, 40.0), "Preset name", 17.0, false);
            }
            match &self.local {
                Load::Ready(l) if l.is_empty() => p.note("No saved presets yet.", 14.0),
                Load::Ready(l) => for it in l.clone() {
                    let id = it["id"].as_str().unwrap_or("").to_string();
                    let Some(r) = p.row(40.0) else { continue };
                    let wall = it["wallpaper"].as_str().unwrap_or("").rsplit('\\').next().unwrap_or("").to_string();
                    let sub = [it["scheme"].as_str().unwrap_or(""), it["mode"].as_str().unwrap_or(""), &wall].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                    p.left(r, if it["from"] == "online" { "cloud_done" } else { "bookmark" }, it["name"].as_str().unwrap_or(""), &sub, 36.0 + 12.0 + 60.0);
                    let did = p.act(Act::Do("delete-local", id.clone()));
                    ui::icon_btn(p.c, p.cx, R::new(r.x + r.w - 36.0, r.y + 2.0, 36.0, 36.0), did, "delete", IconKind::Plain, 20.0, false);
                    if self.busy == id { p.spinner(r.x + r.w - 36.0 - 12.0 - 30.0, r.y + 20.0, 20.0); }
                    else { p.chip_right(R::new(r.x, r.y, r.w - 48.0, r.h), None, "Apply", Act::Do("apply-local", id)); }
                },
                _ => p.spinner_block(),
            }
        });
        p.h2("public", "Community gallery", "github.com/pctrade/end4-pCpresets");        p.card(|p| {
            p.note("Applies each preset's wallpaper, color scheme, workspace labels and transparency. Linux-only parts (Hyprland, Quickshell layouts) are skipped.", 12.0);
            match &self.online {
                Load::Ready(o) if o["error"].is_string() => {
                    let msg = o["error"].as_str().unwrap_or("").to_string();
                    let h = p.c.g.measure_wrapped(&msg, txt(13.0, 400), p.w - 24.0).ceil() + 20.0;
                    if let Some(r) = p.row(h) {
                        p.c.rect(r, 17.0, alpha(p.col("error"), 0.18));
                        p.c.para(&msg, R::new(r.x + 12.0, r.y + 10.0, r.w - 24.0, h - 20.0), txt(13.0, 400), p.col("onSurface"), Align::Left);
                    }
                }
                Load::Ready(o) => {
                    let tiles = o["presets"].as_array().cloned().unwrap_or_default().iter().map(|pr| {
                        let name = pr["name"].as_str().unwrap_or("").to_string();
                        Tile { img: Some(super::preview_path(&name)), badge: String::new(), title: name.replace('_', " "),
                            sub: pr["author"].as_str().filter(|a| !a.is_empty()).map(|a| format!("by {a}")).unwrap_or_default(),
                            busy: self.busy == name, icon: "download", link: Some(super::store::preset_url(&name)), act: Act::Do("apply-online", name), current: false }
                    }).collect();
                    self.grid(p, tiles);
                }
                _ => p.spinner_block(),
            }
        });
    }

    /// A sample card in the current glass settings over your wallpaper; follows a slider while it is dragged.
    fn glass_preview(&mut self, p: &mut Pen) {
        const H: f32 = 150.0;
        let Some(r) = p.row(H + 16.0) else { return };
        let v = |s: &Self, k: &str| { let path = format!("desktop.glass.{k}"); match &s.drag_val { Some((q, x)) if *q == path => *x, _ => s.gn(p.cx, &path) } };
        let tint = crate::glass::tint_rgb(&self.gs(p.cx, "desktop.glass.tint"));
        let g = crate::glass::Glass { frost: v(self, "frost") as f32, haze: v(self, "haze") as f32, pull: v(self, "pull") as f32, rim: v(self, "rimWidth") as f32, sheen: v(self, "sheen") as f32,
            split: v(self, "split") as f32, tint: tint.unwrap_or((0.0, 0.0, 0.0)), tint_strength: if tint.is_some() { v(self, "tintStrength") as f32 } else { 0.0 }, vivid: v(self, "vividness") as f32 }.adapt(&self.cfgc, &p.cx.theme);
        let Some(img) = p.cx.state.v["image"].as_str().filter(|s| !s.is_empty()).map(std::path::PathBuf::from) else { return p.note("Pick a wallpaper picture to see the preview.", 12.0) };
        let (box_, k) = (R::new(r.x + 12.0, r.y + 8.0, r.w - 24.0, H), p.c.scale);
        let (w, h) = ((box_.w * k).round() as u32, (H * k).round() as u32);
        let key = format!("{g:?}|{img:?}|{w}x{h}");
        if self.glass_prev.as_ref().is_none_or(|(c, _)| *c != key) {
            // the face area of a 1920x1080 wallpaper, where a card preview is most telling
            let Some(mut pic) = crate::glass::backdrop(p.c.g, &img, (0, 0, 1920, 1080), (900, 250, w, h)) else { return };
            let card = (w as f32 * 0.2, h as f32 * 0.15, w as f32 * 0.6, h as f32 * 0.7, 23.0 * k);
            let Some(glass) = crate::glass::render(&pic, &[card], &g, k) else { return };
            // lay the glass over the plain picture so the preview is one image
            if let Some(mut m) = tiny_skia::PixmapMut::from_bytes(pic.data_mut(), w, h) {
                m.draw_pixmap(0, 0, glass.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
            }
            self.glass_prev = Some((key, pic));
        }
        if let Some((_, pic)) = &self.glass_prev { p.c.clip_round(box_, 17.0, |c| c.image(pic, box_, 1.0)); }
        let card = R::new(box_.x + box_.w * 0.2, box_.y + H * 0.15, box_.w * 0.6, H * 0.7);
        p.c.text("27\u{b0}C", R::new(card.x + 18.0, card.y + 10.0, card.w - 36.0, 38.0), txt(30.0, 500), 0xFFFFFFFF, Align::Left);
        p.c.text("Karachi  \u{2022}  clear sky", R::new(card.x + 18.0, card.y + 52.0, card.w - 36.0, 18.0), txt(13.0, 400), 0xFFFFFFFF, Align::Left);
    }

    /// Sample bars, drawn the way each visualizer draws them, in the color its setting gives right now.
    fn viz_preview(&mut self, p: &mut Pen, which: &[Viz]) {
        const H: f32 = 76.0;
        let Some(r) = p.row(H + 12.0) else { return };
        let gap = 10.0;
        let w = (r.w - 24.0 - gap * (which.len() - 1) as f32) / which.len() as f32;
        for (i, k) in which.iter().enumerate() {
            let (label, own) = match k { Viz::Island => ("Island", "island.eqColor"), Viz::Bar => ("Bar", "visualizer.barColor"), Viz::Desktop => ("Desktop", "visualizer.desktopColor") };
            let col = self.viz_color(p.cx, own);
            let b = R::new(r.x + 12.0 + i as f32 * (w + gap), r.y + 6.0, w, H);
            p.c.rect(b, 12.0, p.col("surfaceContainer"));
            p.c.text(label, R::new(b.x + 10.0, b.y + 6.0, b.w - 20.0, 14.0), txt(11.0, 400), p.col("onSurfaceVariant"), Align::Left);
            let area = R::new(b.x + 10.0, b.y + 24.0, b.w - 20.0, H - 34.0); // bars stand on its bottom edge
            draw_viz_sample(p.c, *k, area, col);
        }
    }

    /// Sample tray icons as the bar draws them: the first N and the chevron that holds the rest.
    fn tray_preview(&mut self, p: &mut Pen) {
        const H: f32 = 56.0;
        let Some(r) = p.row(H + 12.0) else { return };
        let b = R::new(r.x + 12.0, r.y + 6.0, r.w - 24.0, H);
        p.c.rect(b, 12.0, p.col("surfaceContainerHigh"));
        p.c.text("Bar", R::new(b.x + 10.0, b.y + 6.0, b.w - 20.0, 14.0), txt(11.0, 400), p.col("onSurfaceVariant"), Align::Left);
        let edge = crate::bar::Edge::parse(&self.gs(p.cx, "bar.position"));
        let visible = self.gn(p.cx, "bar.trayVisible").max(0.0) as usize;
        let split = crate::bar::tray_sample_split(self.gb(p.cx, "bar.trayMatchWindows"), visible);
        crate::bar::draw_tray_sample(p.c, p.cx, b.x + 10.0, b.y + 36.0, split, edge);
    }

    /// Sample bar groups at the chosen spacing, drawn by the bar's own group code. Follows the style and group settings above it.
    fn spacing_preview(&mut self, p: &mut Pen) {
        const H: f32 = 64.0;
        let Some(r) = p.row(H + 12.0) else { return };
        let b = R::new(r.x + 12.0, r.y + 6.0, r.w - 24.0, H);
        p.c.rect(b, 12.0, p.col("surfaceContainerHigh"));
        p.c.text("Bar", R::new(b.x + 10.0, b.y + 6.0, b.w - 20.0, 14.0), txt(11.0, 400), p.col("onSurfaceVariant"), Align::Left);
        let spacing = self.gs(p.cx, "bar.spacing");
        let (style, groups) = (self.gs(p.cx, "bar.style"), self.gs(p.cx, "bar.groups"));
        crate::bar::draw_spacing_sample(p.c, p.cx, b.x + 10.0, b.y + 40.0, &spacing, &style, &groups);
    }

    /// Real-time live studio preview showing the bar layout, styles, spacing and Dynamic Island together.
    fn bar_island_studio(&mut self, p: &mut Pen) {
        let pos = self.gs(p.cx, "bar.position");
        // a side bar needs the tall box; a top or bottom bar needs the 36 px header, the 32 px bar with 4 px
        // around it, a 12 px strip of desktop and the box's 8 px bottom edge
        let tall = matches!(pos.as_str(), "left" | "right");
        let h: f32 = if tall { 120.0 } else { 36.0 + 4.0 + 32.0 + 4.0 + 12.0 + 8.0 };
        // no title: the section heading above already names the studio
        let Some(r) = p.studio_box(h, "", "Live Preview") else { return };
        let style = self.gs(p.cx, "bar.style");
        let groups = self.gs(p.cx, "bar.groups");
        let spacing = self.gs(p.cx, "bar.spacing");
        let preview_area = R::new(r.x + 12.0, r.y + 36.0, r.w - 24.0, h - 44.0);
        
        // Desktop wallpaper simulation backdrop
        p.c.rect(preview_area, 10.0, p.col("surfaceContainer"));
        
        // Simulated screen edge bar
        let bar_h = 32.0;
        let bar_r = match pos.as_str() {
            "bottom" => R::new(preview_area.x + 8.0, preview_area.y + preview_area.h - bar_h - 4.0, preview_area.w - 16.0, bar_h),
            "left" => R::new(preview_area.x + 4.0, preview_area.y + 4.0, 36.0, preview_area.h - 8.0),
            "right" => R::new(preview_area.x + preview_area.w - 40.0, preview_area.y + 4.0, 36.0, preview_area.h - 8.0),
            _ => R::new(preview_area.x + 8.0, preview_area.y + 4.0, preview_area.w - 16.0, bar_h),
        };
        
        let bar_bg = match style.as_str() {
            "clear" => alpha(p.col("surface"), 0.25),
            "flat" => p.col("surfaceContainerHigh"),
            "islands" => alpha(p.col("surfaceContainerHigh"), 0.6),
            _ => p.col("surfaceContainerHighest"),
        };
        let bar_radius = if style == "flat" { 0.0 } else { 10.0 };
        p.c.rect(bar_r, bar_radius, bar_bg);
        
        let group_bg = match groups.as_str() {
            "filled" => p.col("secondaryContainer"),
            "outlined" => alpha(p.col("outlineVariant"), 0.5),
            _ => alpha(p.col("surface"), 0.0),
        };
        let gap = match spacing.as_str() {
            "tight" => 4.0,
            "roomy" => 10.0,
            _ => 6.0,
        };
        
        // Workspaces preview group
        let ws_w = 42.0;
        let ws_r = R::new(bar_r.x + gap, bar_r.y + 4.0, ws_w, bar_r.h - 8.0);
        if groups != "none" { p.c.rect(ws_r, 6.0, group_bg); }
        p.c.text("1 · 2", ws_r, txt(11.0, 500), p.col("onSurface"), Align::Center);
        
        // Dynamic Island pill on the bar
        let island_w = (preview_area.w * 0.45).clamp(140.0, 220.0);
        let island_x = bar_r.x + (bar_r.w - island_w) / 2.0;
        let island_r = R::new(island_x, bar_r.y + 3.0, island_w, bar_r.h - 6.0);
        p.c.rect(island_r, 10.0, p.col("inverseSurface"));
        
        // Album art dot
        p.c.circle(island_r.x + 12.0, island_r.y + island_r.h / 2.0, 6.0, p.col("primary"));
        // Song text
        p.c.text("Zor Studio", R::new(island_r.x + 24.0, island_r.y, island_r.w - 60.0, island_r.h), txt(11.0, 500), p.col("inverseOnSurface"), Align::Left);
        // Live visualizer bars in the island
        let eq_col = p.col("primary");
        crate::bar::draw_eq(p.c, island_r.x + island_r.w - 22.0, island_r.y + island_r.h - 7.0, eq_col, &crate::bar::EQ_SAMPLE);
        
        // Clock group on the right
        let clock_w = 42.0;
        let clock_r = R::new(bar_r.x + bar_r.w - clock_w - 6.0, bar_r.y + 4.0, clock_w, bar_r.h - 8.0);
        if groups != "none" { p.c.rect(clock_r, 6.0, group_bg); }
        p.c.text("18:50", clock_r, txt(11.0, 500), p.col("onSurface"), Align::Center);
    }

    fn bar(&mut self, p: &mut Pen) {
        p.h2("preview", "Bar & Island Studio", "");
        p.card(|p| {
            self.bar_island_studio(p);
        });
        p.h2("toolbar", "Bar", "");
        p.card(|p| {
            self.sw(p, "automaticTiling", "Automatic window tiling", "Arrange new windows automatically. Off: windows float; workspaces and shortcuts stay active. Existing windows keep their state", "grid_view");
            self.num(p, "workspaces", "Workspaces shown", 1, 20, "grid_view");
            self.num(p, "workspacesMain", "Workspaces on the main monitor", 1, 9, "monitor");
            self.sw(p, "workspacesRebind", "Rebind GlazeWM to match", "Changing the number above also edits and reloads GlazeWM's config. Off: only the bar changes", "sync_alt");
            let many = |a: &[&str]| json!(a);
            let labels = vec![
                (json!([]), "Numbers (1 2 3)".to_string()),
                (many(&["一", "二", "三", "四", "五", "六", "七", "八", "九", "十"]), "Kanji (一 二 三)".to_string()),
                (many(&["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"]), "Roman (I II III)".to_string()),
                (many(&["①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩"]), "Circled (① ② ③)".to_string()),
            ];
            self.pick(p, "workspaceLabels", labels, "Workspace labels", "What the active workspace shows", "label", 260.0);
            self.sw(p, "alwaysShowNumbers", "Always show workspace labels", "Otherwise only the active one shows a label", "pin");
            let now = crate::util::now();
            let formats: Vec<(Value, String)> = CLOCK_FORMATS.iter().map(|f| (json!(f), crate::sys::luxon(f, &now))).collect();
            self.pick(p, "clockFormat", formats, "Clock format", "Shown as it looks right now", "schedule", 260.0);
            self.seg(p, "tempUnit", &[("C", "°C"), ("F", "°F")], "Temperature", "thermostat");
            self.sw(p, "showKeyboardLayout", "Keyboard layout indicator", "", "keyboard");
            self.sw(p, "bar.trayMatchWindows", "Match Windows", "Icons Windows shows on the taskbar go on the bar, the rest in the chevron", "rule");
            if !self.gb(p.cx, "bar.trayMatchWindows") { self.num(p, "bar.trayVisible", "Tray icons shown (0 = all)", 0, 12, "keyboard_arrow_up"); }
            self.tray_preview(p);
            self.sw(p, "visualizer.bar", "Visualizer in the bar", "Small cava-style bars next to the media", "graphic_eq");
            if self.gb(p.cx, "visualizer.bar") {
                self.color(p, "visualizer.barColor", "Bar visualizer color", "Empty follows the visualizer color", "palette");
                self.viz_preview(p, &[Viz::Bar]);
            }
        });
        p.h2("dashboard_customize", "Bar layout", "");
        p.card(|p| {
            if crate::macos::on(&p.cx.cfg) {
                p.note("The macOS menu bar is on, so everything here except Show the bar and the full screen switches waits for the Standard bar. Change it in Coastal desktop > Menu bar.", 12.0);
            }
            self.seg(p, "bar.visibility", &[("", "Follow preset"), ("on", "On"), ("off", "Off")], "Show the bar", "visibility");
            self.seg(p, "bar.position", &[("top", "Top"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right")], "Bar position", "vertical_align_top");
            self.sw(p, "bar.hideFullscreen", "Hide in full screen", "The bar hides on a monitor while an app (a game, a video) covers it", "fullscreen");
        self.sw(p, "autoGameMode", "Pause while a game is full screen", "Hides the bars and windows and stops polling, then brings them back", "sports_esports");
            p.note("Side bars show icons and short text only (no window title). Moving the bar frees or takes screen space for windows after zorui restarts.", 12.0);
            self.seg(p, "bar.style", &[("float", "Float"), ("flat", "Flat"), ("islands", "Islands"), ("clear", "Clear")], "Bar style", "style");
            self.seg(p, "bar.groups", &[("filled", "Filled"), ("outlined", "Outlined"), ("none", "None")], "Group backgrounds", "rounded_corner");
            self.seg(p, "bar.spacing", &[("tight", "Tight"), ("cozy", "Cozy"), ("roomy", "Roomy")], "Space between groups", "space_bar");
            self.spacing_preview(p);
            self.slider(p, "bar.titleWidth", "Window title width", Sl { min: 10.0, max: 40.0, step: 1.0, fmt: Fmt::PctInt }, "width");
            p.note("Drag a part up or down to change its order (top shows first), or into another column. Or click it and use the arrow keys.", 12.0);
            self.bar_columns(p);
            p.lead_label("Utility buttons");
            let cur = self.garr(p.cx, "bar.utils");
            p.chips([("snip", "Screen snip"), ("pick", "Color picker"), ("wall", "Wallpaper"), ("mode", "Dark mode")].iter()
                .map(|(v, l)| (l.to_string(), None, cur.iter().any(|c| c == v), Act::Do("bu", v.to_string()))).collect());
        });
        p.h2("desktop_windows", "Desktop", "");
        p.card(|p| {
            let browse = "Customize";
            let width = chip_w(p.c, browse, false);
            if let Some(r) = p.row_sub(40.0, "landscape", "Wallpaper, clock, menu bar and Dock", width) {
                p.left(r, "landscape", "Coastal desktop", "Wallpaper, clock, menu bar and Dock", width);
                p.chip_right(r, None, browse, Act::PageLink(registry::index_of(registry::Page::Coastal)));
            }
            self.sw(p, "frame.enabled", "Screen frame", "A thin rounded frame around the screen", "crop_free");
            self.slider(p, "frame.thickness", "Frame thickness", px(1.0, 40.0, 1.0), "line_weight");
            self.slider(p, "frame.radius", "Frame corner radius", px(0.0, 80.0, 2.0), "rounded_corner");
            self.sw(p, "taskbar.hide", "Hide the Windows taskbar", "The dock and bar replace it. Start still opens with the Win key. It comes back when zorui quits", "hide_source");
            self.sw(p, "visualizer.desktop", "Desktop visualizer", "Audio bars along the bottom of the screen (cava)", "equalizer");
            self.num(p, "visualizer.bars", "Visualizer bars", 16, 160, "bar_chart");
            self.color(p, "visualizer.color", "Visualizer color", "Every visualizer, unless one has its own. Empty follows the theme", "palette");
            self.color(p, "visualizer.desktopColor", "Desktop visualizer color", "Empty follows the visualizer color", "palette");
            self.viz_preview(p, &[Viz::Island, Viz::Bar, Viz::Desktop]);
            self.text(p, "userName", "Your name", "Shown in the greeting and sidebar", "person");
        });
    }

    fn coastal_component(&mut self, p: &mut Pen, key: &str, title: &str, standard: &str, coastal: &str, icon: &str) -> bool {
        let path = format!("desktop.coastalOptions.{key}");
        self.pick(p, &path, opts(&[("", "Follow preset"), ("standard", standard), ("coastal", coastal)]), title, "", icon, 148.0);
        self.coastal_on(p.cx, key)
    }

    /// Whether the component `key` uses its macOS look: its own choice, else the preset's.
    fn coastal_on(&self, cx: &crate::app::Ctx, key: &str) -> bool {
        match self.gs(cx, &format!("desktop.coastalOptions.{key}")).as_str() {
            "coastal" => true,
            "standard" => false,
            _ => self.gb(cx, "desktop.coastal"),
        }
    }

    /// Every setting of the desktop widgets. The Standard and macOS styles share the list, the content and the placement;
    /// the rows only one of them reads show for that style alone.
    fn widgets(&mut self, p: &mut Pen) {
        use crate::desk::mac;

        let macos = self.coastal_on(p.cx, "widgetStyle");
        p.h2("widgets", "Widgets", "");
        p.card(|p| {
            self.sw(p, "desktopWidgets", "Desktop widgets", "Pick the widgets below, then drag them anywhere on the desktop", "widgets");
            if self.get(p.cx, "desktopWidgets").as_bool() == Some(false) { return; }
            self.coastal_component(p, "widgetStyle", "Widget style", "Standard", "macOS", "widgets");
            let cur = self.garr(p.cx, "desktop.widgets");
            p.chips(DESKTOP_WIDGETS.iter().map(|(id, n)| (n.to_string(), None, cur.iter().any(|c| c == id), Act::Do("dwidget", id.to_string()))).collect());
            self.sw(p, "desktop.snap", "Snap widgets into alignment", "Dragged widgets line up with each other. Hold Alt to drag freely", "grid_on");
            if self.get(p.cx, "desktop.snap").as_bool() != Some(false) {
                self.sw(p, "desktop.snapLines", "Alignment guides", "Show a line where a dragged widget lines up with another", "straighten");
            }
            let (reset, sub) = ("Reset positions", if macos { "Return the widgets to their starting positions" } else { "Put every widget back in one column on the left" });
            let width = chip_w(p.c, reset, false);
            if let Some(r) = p.row_sub(40.0, "restart_alt", sub, width) {
                p.left(r, "restart_alt", "Widget positions", sub, width);
                p.chip_right(r, None, reset, Act::Do(if macos { "coastal-reset-widgets" } else { "reset-desk" }, String::new()));
            }
        });
        p.h2("style", "Appearance", "");
        p.card(|p| {
            if macos {
                let widgets = self.garr(p.cx, "desktop.widgets");
                let shown: Vec<(&str, &str)> = DESKTOP_WIDGETS.into_iter().filter(|(id, _)| widgets.iter().any(|w| w == id)).collect();
                if shown.is_empty() { p.note("Pick a widget first.", 12.0); return; }
                let fraction = |min, max| Sl { min, max, step: 0.05, fmt: Fmt::Pct };
                p.lead_label("Desktop preview");
                self.mac_widgets_preview(p, &shown.iter().map(|(id, _)| *id).collect::<Vec<_>>());
                self.slider(p, "desktop.coastalOptions.widgetSize", "Widget size", fraction(0.8, 1.5), "aspect_ratio");
                self.slider(p, "desktop.coastalOptions.widgetOpacity", "Widget opacity", fraction(0.35, 1.0), "opacity");
                self.slider(p, "desktop.coastalOptions.widgetRadius", "Widget corner radius", px(4.0, 32.0, 1.0), "rounded_corner");
                self.color(p, "desktop.coastalOptions.widgetTint", "Widget tint", "Empty follows the day and night appearance", "palette");
                for (id, name) in shown.iter().filter(|(id, _)| mac::sizes(id).len() > 1) {
                    let sizes: Vec<_> = mac::Size::NAMES.into_iter().filter(|s| mac::sizes(id).contains(&s.0)).map(|s| (s.1, s.2)).collect();
                    self.seg(p, &mac::size_path(id), &sizes, name, "photo_size_select_small");
                }
                return;
            }
            let styles = [("cookie", "Cookie"), ("analog", "Analog"), ("digital", "Digital"), ("pixel", "Pixel"), ("daily", "Daily")];
            self.pick(p, "desktop.clock", opts(&styles), "Clock style", "", "schedule", 160.0);
            if self.gs(p.cx, "desktop.clock") == "daily" {
                use crate::desk::daily::{self, Display, Variant};
                self.pick(p, "desktop.dailyClock", opts(&daily::OPTIONS), "Daily layout", "", "view_agenda", 160.0);
                let variant = Variant::parse(&self.gs(p.cx, "desktop.dailyClock"));
                p.note("Desktop preview", 12.0);
                if let Some(r) = p.row(variant.height()) {
                    let r = R::new(r.x, r.y, r.w.min(302.0), r.h);
                    daily::paint(p.c, &p.cx.theme, r, variant, &Display::sample(&self.gs(p.cx, "tempUnit")));
                }
            }
            self.sw(p, "desktop.clockVertical", "Stacked digital clock", "Hours over minutes, for the Digital style", "view_agenda");
            self.sw(p, "desktop.glass.enable", "Glass cards", "Cards show the wallpaper behind them, blurred and bent at the rim. A preset with glass turns this on", "blur_on");
            if self.get(p.cx, "desktop.glass.enable") == json!(true) {
                self.sw(p, "desktop.glass.adaptive", "Adaptive card tint", "Use the wallpaper palette and brightness instead of the manual tint below", "contrast");
                self.slider(p, "desktop.glass.haze", "Glass blur", px(0.0, 20.0, 1.0), "blur_on");
                self.slider(p, "desktop.glass.pull", "Glass bend at the edge", Sl { min: 0.0, max: 100.0, step: 5.0, fmt: Fmt::PctInt }, "lens_blur");
                self.slider(p, "desktop.glass.rimWidth", "Glass edge width", px(4.0, 40.0, 1.0), "border_outer");
                self.slider(p, "desktop.glass.sheen", "Glass highlight", Sl { min: 0.0, max: 1.0, step: 0.05, fmt: Fmt::Pct }, "light_mode");
                self.slider(p, "desktop.glass.split", "Glass colour fringe", Sl { min: 0.0, max: 0.3, step: 0.01, fmt: Fmt::Pct }, "gradient");
                self.slider(p, "desktop.glass.frost", "Glass frosting", Sl { min: 0.0, max: 0.2, step: 0.01, fmt: Fmt::Pct }, "ac_unit");
                self.slider(p, "desktop.glass.vividness", "Glass colour strength", Sl { min: 0.5, max: 2.0, step: 0.05, fmt: Fmt::Pct }, "palette");
                self.seg(p, "desktop.glass.tint", &[("transparent", "No tint"), ("black", "Dark"), ("white", "Light")], "Glass tint", "contrast");
                self.slider(p, "desktop.glass.tintStrength", "Glass tint strength", Sl { min: 0.0, max: 1.0, step: 0.05, fmt: Fmt::Pct }, "opacity");
                self.glass_preview(p);
            }
        });
        p.h2("text_fields", "Content", "");
        p.card(|p| {
            p.note("World clock cities: pick as many as you like.", 12.0);
            let cur = self.garr(p.cx, "desktop.worldClocks");
            p.chips(CITIES.iter().map(|(tz, n)| (n.to_string(), None, cur.iter().any(|c| c == tz), Act::Do("tz", tz.to_string()))).collect());
            self.text(p, "desktop.text", "Custom text", "Shown by the Custom text card", "text_fields");
        });
        if !macos {
            p.h2("aspect_ratio", "Card sizes", "");
            p.card(|p| {
                for id in crate::desk::SIZED {
                    let name = DESKTOP_WIDGETS.iter().find(|w| w.0 == id).map_or(id, |w| w.1);
                    if let Some(r) = p.row(40.0) {
                        p.left(r, "aspect_ratio", name, "", 130.0);
                        self.select_box(p, &format!("desktop.sizes.{id}"), opts(&CARD_SIZES), R::new(r.x + r.w - 130.0, r.y, 130.0, 40.0));
                    }
                }
                let path = "desktop.sizes.resources";
                self.pick(p, path, opts(&[("", "Compact"), ("1x3", "Row"), ("3x1", "Stack")]), "Resources layout", "", "monitoring", 130.0);
                let mode = self.gs(p.cx, path);
                let (w, h) = crate::desk::resources_size(&mode);
                p.note("Desktop preview", 12.0);
                if let Some(r) = p.row(h) {
                    let frame = R::new(r.x + 4.0, r.y + 4.0, r.w.min(w) - 8.0, h - 8.0);
                    crate::desk::paint_resources(p.c, p.cx, frame, &mode, crate::desk::resource_sample(), None);
                }
                p.note("Size in grid cells, rows by columns. The other cards fit their content. Media only takes the size while something plays.", 12.0);
            });
        }
        p.h2("image", "Image cards", "");
        p.card(|p| {
            for (i, id) in ["image1", "image2", "image3", "sticker"].into_iter().enumerate() {
                let file = self.gs(p.cx, &format!("desktop.images.{id}.file"));
                let on = self.garr(p.cx, "desktop.widgets").iter().any(|w| w == id);
                if let Some(r) = p.row(40.0) {
                    let sub = if file == "wallpaper.jpg" { "Your wallpaper" } else if !file.is_empty() { "Picture chosen" } else { "No picture yet" };
                    let (w1, w2, w3) = (chip_w(p.c, "Choose", true), chip_w(p.c, "Wallpaper", true), chip_w(p.c, if on { "On" } else { "Off" }, true));
                    p.left(r, "image", &if id == "sticker" { "Sticker".into() } else { format!("Image {}", i + 1) }, sub, 130.0 + w1 + w2 + w3 + 36.0);
                    let mut x = r.x + r.w;
                    x -= w3; let a = p.act(Act::Do("dwidget", id.into()));
                    ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some(if on { "visibility" } else { "visibility_off" }), if on { "On" } else { "Off" }, on);
                    x -= w2 + 12.0; let a = p.act(Act::Do("wall-image", id.into()));
                    ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("wallpaper"), "Wallpaper", false);
                    x -= w1 + 12.0; let a = p.act(Act::Do("pick-image", id.into()));
                    ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("folder_open"), "Choose", false);
                    self.select_box(p, &format!("desktop.images.{id}.shape"), opts(&IMAGE_SHAPES), R::new(x - 12.0 - 130.0, r.y, 130.0, 40.0));
                }
                if !macos { self.slider(p, &format!("desktop.images.{id}.size"), &if id == "sticker" { "Sticker size".into() } else { format!("Image {} size", i + 1) }, px(120.0, 800.0, 10.0), "aspect_ratio"); }
            }
            p.note("Choosing a picture turns its card on. On/Off shows or hides the card.", 12.0);
        });
        p.h2("waving_hand", "Greeting card", "");
        p.card(|p| {
            self.text(p, "desktop.greet.text", "Greeting", "Empty for \"Hi, {name}!\". {name} is your name", "title");
            self.text(p, "desktop.greet.sub", "Second line", "Empty for Good Morning / Afternoon / Evening. {name} works here too", "short_text");
            self.sw(p, "desktop.greet.date", "Date line", "Today • weekday, day and month", "today");
            let file = self.gs(p.cx, "desktop.greet.file");
            if let Some(r) = p.row(40.0) {
                let (w1, w2) = (chip_w(p.c, "Choose", true), chip_w(p.c, "Use initial", true));
                let right = 130.0 + 12.0 + w1 + if file.is_empty() { 0.0 } else { 12.0 + w2 };
                p.left(r, "account_circle", "Avatar", if file.is_empty() { "Your initial" } else { "Picture chosen" }, right);
                let mut x = r.x + r.w;
                if !file.is_empty() {
                    x -= w2; let a = p.act(Act::Do("greet-initial", String::new()));
                    ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("close"), "Use initial", false);
                    x -= 12.0;
                }
                x -= w1; let a = p.act(Act::Do("pick-image", "greet".into()));
                ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("folder_open"), "Choose", false);
                let mut o = vec![(json!(""), "Default".to_string())];
                o.extend(opts(&IMAGE_SHAPES));
                self.select_box(p, "desktop.greet.shape", o, R::new(x - 12.0 - 130.0, r.y, 130.0, 40.0));
            }
        });
        p.h2("timer", "Pomodoro", "");
        p.card(|p| {
            self.num(p, "timer.focus", "Focus minutes", 1, 180, "center_focus_strong");
            self.num(p, "timer.short", "Short break minutes", 1, 60, "coffee");
            self.num(p, "timer.long", "Long break minutes", 1, 120, "weekend");
            self.num(p, "timer.cycles", "Focus sessions before a long break", 1, 12, "repeat");
        });
    }

    fn coastal(&mut self, p: &mut Pen) {
        use crate::desk::coastal::{self, ClockStyle};

        p.h2("landscape", "Scene", "");
        p.card(|p| {
            self.sw(p, "desktop.coastal", "Coastal preset", "Sets the default for components using Follow preset", "landscape");
            self.coastal_component(p, "wallpaperStyle", "Desktop wallpaper", "Windows", "Day & night", "wallpaper");
            self.seg(p, "desktop.coastalOptions.mode",
                &[("solar", "Sunrise & sunset"), ("fixed", "Schedule"), ("day", "Day"), ("night", "Night")],
                "Day and night", "dark_mode");
            match self.gs(p.cx, "desktop.coastalOptions.mode").as_str() {
                "fixed" => {
                    self.text_ph(p, "desktop.coastalOptions.dayAt", "Day starts", "Local time in 24-hour HH:MM format", "light_mode", "06:00");
                    self.text_ph(p, "desktop.coastalOptions.nightAt", "Night starts", "Local time in 24-hour HH:MM format", "dark_mode", "18:00");
                }
                "solar" => p.note("Uses 6 am and 6 pm when local sunrise and sunset are unavailable.", 12.0),
                _ => {}
            }
        });
        p.card(|p| {
            for (night, phase, name) in [(false, "day", "Day wallpaper"), (true, "night", "Night wallpaper")] {
                let file = self.gs(p.cx, if night { "desktop.coastalOptions.wallNight" } else { "desktop.coastalOptions.wallDay" });
                p.tag(name, "Choose a local picture or restore the bundled coastline");
                p.lead_label(name);
                let mut actions = vec![("Choose image".into(), Some("image"), false, Act::Do("pick-image", format!("coastal-{phase}")))];
                if !file.is_empty() { actions.push(("Use bundled image".into(), Some("restart_alt"), false, Act::Do("coastal-reset-wall", phase.into()))); }
                p.chips(actions);
                let width = p.w.min(336.0);
                if let Some(r) = p.row(width * 9.0 / 16.0 + 8.0) {
                    let r = R::new(r.x, r.y, width, width * 9.0 / 16.0);
                    self.coastal_wallpaper_preview(p, &file, night, r);
                }
            }
        });

        let fraction = |min, max| Sl { min, max, step: 0.05, fmt: Fmt::Pct };
        p.h2("schedule", "Clock", "");
        p.card(|p| {
            if !self.coastal_component(p, "clockLayout", "Wallpaper clock", "Off", "On", "schedule") { return; }
            self.sw(p, "desktop.coastalOptions.clockVisible", "Show the clock", "Display a live clock over the wallpaper", "schedule");
            if !self.gb(p.cx, "desktop.coastalOptions.clockVisible") { return; }
            self.seg(p, "desktop.coastalClock", &ClockStyle::OPTIONS, "Clock style", "schedule");
            self.seg(p, "desktop.coastalOptions.clockFormat", &[("system", "System"), ("12h", "12-hour"), ("24h", "24-hour")], "Time format", "av_timer");
            let fonts = FONTS.get_or_init(|| p.c.g.families());
            let mut choices = vec![(json!(""), "Use desktop font".to_string())];
            choices.extend(fonts.iter().map(|name| (json!(name), name.clone())));
            self.pick(p, "desktop.coastalOptions.clockFont", choices, "Clock font", "", "font_download", 234.0);
            p.lead_label("Desktop preview");
            let width = p.w.min(440.0);
            if let Some(r) = p.row(width * 9.0 / 16.0 + 8.0) {
                let cfg = self.coastal_preview_config(p.cx, &["clockVisible", "clockSize", "clockX", "clockY", "clockFormat",
                    "clockColor", "clockDepth", "clockTransparency", "clockRidgeOverlap", "clockFont", "mode", "wallDay", "wallNight"]);
                let night = coastal::night(p.cx);
                let file = coastal::wallpaper_name(&cfg, night);
                let scene = R::new(r.x, r.y, width, width * 9.0 / 16.0);
                let bundled = self.coastal_wallpaper_preview(p, file, night, scene);
                let wallpaper = self.coastal_previews.last().and_then(|preview| preview.picture.as_ref());
                let mut sample = coastal::clock_sample();
                if !night { sample.wHour = 9; }
                p.c.clip_round(scene, 12.0, |c| coastal::draw_clock(c, &cfg, &sample, scene, night, bundled, wallpaper));
            }
            self.slider(p, "desktop.coastalOptions.clockTransparency", "Clock transparency",
                Sl { min: 0.0, max: 1.0, step: 0.01, fmt: Fmt::Pct }, "opacity");
            self.sw(p, "desktop.coastalOptions.clockDepth", "Place behind the ridge", "Available on the bundled wallpapers", "layers");
            if self.gb(p.cx, "desktop.coastalOptions.clockDepth") {
                self.slider(p, "desktop.coastalOptions.clockRidgeOverlap", "Ridge overlap",
                    Sl { min: 0.0, max: 0.65, step: 0.01, fmt: Fmt::Pct }, "height");
            }
            self.slider(p, "desktop.coastalOptions.clockSize", "Clock size", fraction(0.5, 1.6), "format_size");
            self.slider(p, "desktop.coastalOptions.clockX", "Horizontal position", fraction(0.25, 0.75), "width");
            self.slider(p, "desktop.coastalOptions.clockY", "Vertical offset", fraction(-0.25, 0.30), "height");
            self.color(p, "desktop.coastalOptions.clockColor", "Clock color", "Empty follows the day and night appearance", "palette");
        });

        p.h2("toolbar", "Menu bar", "");
        p.card(|p| {
            if !self.coastal_component(p, "barStyle", "Horizontal bar", "Standard", "macOS", "toolbar") { return; }
            self.slider(p, "desktop.coastalOptions.barHeight", "Menu bar height", px(24.0, 56.0, 1.0), "height");
            self.slider(p, "desktop.coastalOptions.barOpacity", "Menu bar opacity", fraction(0.0, 0.9), "opacity");
            self.color(p, "desktop.coastalOptions.barTint", "Menu bar tint", "Visible when opacity is above zero", "palette");
            self.sw(p, "desktop.coastalOptions.tray", "App icons", "Icons of background apps, in one tone", "more_horiz");
            if self.gb(p.cx, "island.visible") {
                self.sw(p, "desktop.coastalOptions.island", "Dynamic Island", "In the middle of the menu bar. When off, agents, recordings, timers and songs show as icons", "pill");
            } else {
                p.note("The Dynamic Island is off. Turn on Show Dynamic Island on its own page to use it here.", 12.0);
            }
            p.note("The menu bar shows the front app's own menus. Workspaces and other bar modules belong to the Standard bar.", 12.0);
            p.lead_label("Menu bar preview");
            let cfg = self.coastal_preview_config(p.cx, &["barHeight", "barOpacity", "barTint", "tray", "island", "wallDay", "wallNight"]);
            let height = crate::macos::menubar::height(&cfg);
            if let Some(r) = p.row(height + MENU_PREVIEW_ROOM) {
                let night = coastal::night(p.cx);
                let area = R::new(r.x, r.y, r.w, r.h);
                self.coastal_wallpaper_preview(p, coastal::wallpaper_name(&cfg, night), night, area);
                p.c.clip_round(area, 12.0, |c| crate::macos::menubar::paint_preview(c, &cfg, R::new(area.x, area.y, area.w, height)));
            }
        });

        p.h2("folder", "Finder and Apps", "");
        p.card(|p| {
            self.sw(p, "native.quick-look", "Quick Look", "Space previews the file picked in File Explorer, on the desktop or in the Finder", "visibility");
            let wall = self.gs(p.cx, "desktop.coastalOptions.wallpaperStyle");
            if wall == "coastal" || (wall != "standard" && self.gb(p.cx, "desktop.coastal")) {
                self.sw(p, "desktop.coastalOptions.desktopIcons", "Desktop icons", "Shows the files on your desktop over the wallpaper", "desktop_windows");
                if self.gb(p.cx, "desktop.coastalOptions.desktopIcons") { self.sw(p, "desktop.coastalOptions.stacks", "Stacks", "Files of one kind share a pile. Click it to open it", "stacks"); }
            }
            let bar = self.gs(p.cx, "desktop.coastalOptions.barStyle");
            if bar == "standard" || (bar != "coastal" && !self.gb(p.cx, "desktop.coastal")) { p.note("Apps and Finder come with the macOS menu bar. Set Horizontal bar to macOS to use them.", 12.0); return; }
            self.sw(p, "desktop.coastalOptions.apps", "Apps on the Windows key", "Opens the Apps panel in place of the Start menu", "apps");
            self.sw(p, "desktop.coastalOptions.finder", "Finder", "Folders open in a macOS Finder window", "folder");
            if self.gb(p.cx, "desktop.coastalOptions.finder") {
                self.sw(p, "desktop.coastalOptions.finderTakeover", "Replace File Explorer windows", "A folder another app opens shows in the Finder too", "swap_horiz");
            }
        });

        p.h2("dock_to_bottom", "Dock", "");
        p.card(|p| {
            self.seg(p, "dock.visibility", &[("", "Follow preset"), ("on", "On"), ("off", "Off")], "Show the Dock", "visibility");
            let preset = self.gb(p.cx, "desktop.coastal");
            match self.gs(p.cx, "dock.visibility").as_str() {
                "off" => return,
                "" if preset && !self.gb(p.cx, "desktop.coastalOptions.dock") => return,
                "" if !preset && !self.gb(p.cx, "dock.enabled") => return,
                _ => {}
            }
            self.seg(p, "dock.position", &[("", "Follow preset"), ("bottom", "Bottom"), ("right", "Right")], "Dock position", "dock_to_right");
            self.seg(p, "dock.show", &[("", "Follow preset"), ("always", "Always"), ("desktop", "On desktop"), ("edge", "On hover")], "Dock reveal", "visibility");
            if !self.coastal_component(p, "dockStyle", "Dock appearance", "Standard", "macOS", "style") {
                self.seg(p, "dock.style", &[("hug", "Hug"), ("float", "Float"), ("plain", "Plain")], "Dock style", "style");
                self.slider(p, "dock.iconSize", "Dock icon size", px(20.0, 56.0, 2.0), "aspect_ratio");
                self.slider(p, "dock.radius", "Dock corner radius", px(0.0, 40.0, 2.0), "rounded_corner");
                return;
            }
            p.note("This Dock takes the place of the Windows taskbar. Always keeps a strip of the screen free for it.", 12.0);
            p.lead_label("Dock hover preview");
            let cfg = self.coastal_preview_config(p.cx, &["dockEdge", "dockSize", "dockRadius", "dockGap", "dockOpacity", "dockTint",
                "dockMagnification", "dockBlur", "wallDay", "wallNight"]);
            let vertical = match self.gs(p.cx, "dock.position").as_str() {
                "right" => true,
                "bottom" => false,
                _ if preset => coastal::string(&cfg, "dockEdge") == "right",
                _ => self.gs(p.cx, "dock.side") == "right",
            };
            if let Some(r) = p.row(crate::dock::coastal_preview_height(&cfg, vertical)) {
                let night = coastal::night(p.cx);
                let area = R::new(r.x, r.y, r.w.min(560.0), r.h);
                self.coastal_wallpaper_preview(p, coastal::wallpaper_name(&cfg, night), night, area);
                let wallpaper = self.coastal_previews.last().and_then(|preview| preview.picture.as_ref());
                p.c.clip_round(area, 12.0, |c| crate::dock::paint_coastal_preview(c, &cfg, area, night, vertical, wallpaper));
            }
            self.slider(p, "desktop.coastalOptions.dockBlur", "Wallpaper blur", px(0.0, 28.0, 1.0), "blur_on");
            self.slider(p, "desktop.coastalOptions.dockSize", "Dock icon size", px(20.0, 96.0, 1.0), "format_size");
            self.slider(p, "desktop.coastalOptions.dockMagnification", "Hover magnification", Sl { min: 0.0, max: 1.0, step: 0.01, fmt: Fmt::Pct }, "zoom_in");
            self.slider(p, "desktop.coastalOptions.dockRadius", "Dock corner radius", px(0.0, 36.0, 1.0), "rounded_corner");
            self.slider(p, "desktop.coastalOptions.dockGap", "Distance from screen edge", px(0.0, 24.0, 1.0), "space_bar");
            self.slider(p, "desktop.coastalOptions.dockOpacity", "Dock opacity", fraction(0.0, 1.0), "opacity");
            self.color(p, "desktop.coastalOptions.dockTint", "Dock tint", "Empty follows the day and night appearance", "palette");
        });
    }

    fn coastal_preview_config(&self, cx: &crate::app::Ctx, keys: &[&str]) -> conf::Config {
        let mut value = cx.cfg.0.clone();
        value["desktop"]["coastalClock"] = self.get(cx, "desktop.coastalClock");
        value["desktop"]["widgets"] = self.get(cx, "desktop.widgets");
        for key in keys {
            let path = format!("desktop.coastalOptions.{key}");
            value["desktop"]["coastalOptions"][key] = self.preview_value(cx, &path);
        }
        conf::Config(value)
    }

    /// The widgets that are on, laid out as on the desktop and drawn by the same code, with made-up data.
    fn mac_widgets_preview(&mut self, p: &mut Pen, ids: &[&str]) {
        use crate::desk::{coastal, mac, Card};
        let mut cfg = self.coastal_preview_config(p.cx, &["widgetSize", "widgetOpacity", "widgetRadius", "widgetTint", "wallDay", "wallNight"]);
        for id in ids { cfg.0["desktop"]["coastalOptions"]["sizes"][*id] = self.get(p.cx, &mac::size_path(id)); }
        let sizes: Vec<(f32, f32)> = ids.iter().map(|id| mac::tile_size(&cfg, id)).collect();
        let zoom = coastal::number(&cfg, "widgetSize", 1.0, 0.8, 1.5);
        let places = mac::arrange(&sizes, &[], R::new(0.0, 0.0, 1e5, WIDGET_PREVIEW_H * zoom), zoom);
        let (w, h) = places.iter().zip(&sizes).fold((0.0f32, 0.0f32), |(w, h), (at, size)| (w.max(at.0 + size.0), h.max(at.1 + size.1)));
        let fit = ((p.w - 2.0 * WIDGET_PREVIEW_PAD) / w.max(1.0)).min(1.0);
        let Some(r) = p.row(h * fit + 2.0 * WIDGET_PREVIEW_PAD) else { return };
        let night = coastal::night(p.cx);
        self.coastal_wallpaper_preview(p, coastal::wallpaper_name(&cfg, night), night, r);
        let weather = coastal::sample_weather();
        let face = mac::Face::sample(&cfg, &weather, night);
        let (scale, margin) = (p.c.scale * fit, coastal::WINDOW_MARGIN);
        let drawn_from = format!("{night} {} {} {} {}", cfg.0["desktop"], cfg.str("tempUnit"), cfg.str("userName"), cfg.get("font"));
        for ((id, at), size) in ids.iter().zip(places).zip(sizes) {
            let (pw, ph) = ((((size.0 + 2.0 * margin) * scale).round() as u32).max(1), (((size.1 + 2.0 * margin) * scale).round() as u32).max(1));
            let key = format!("{pw}x{ph} {drawn_from}");
            if self.mac_cards.get(*id).is_none_or(|kept| kept.1 != key) {
                let Some(mut layer) = crate::gfx::Pixmap::new(pw, ph) else { continue };
                let mut card = self.mac_cards.remove(*id).map_or_else(|| Card::mac(id), |kept| kept.0);
                if let Some(mut c) = crate::gfx::Canvas::new(p.c.g, layer.data_mut(), pw, ph, scale, 0) { card.paint_mac(&mut c, p.cx, &face); }
                self.mac_cards.insert(id.to_string(), (card, key, layer));
            }
            p.c.image(&self.mac_cards[*id].2, R::new(r.x + WIDGET_PREVIEW_PAD + (at.0 - margin) * fit, r.y + WIDGET_PREVIEW_PAD + (at.1 - margin) * fit, pw as f32 / p.c.scale, ph as f32 / p.c.scale), 1.0);
        }
    }

    fn preview_value(&self, cx: &crate::app::Ctx, path: &str) -> Value {
        if self.pick_path.as_deref() == Some(path) {
            return self.picker.as_ref().map_or_else(|| self.get(cx, path), |picker| json!(picker.hex()));
        }
        self.drag_val.as_ref().filter(|(active, _)| active == path)
            .map_or_else(|| self.get(cx, path), |(_, value)| json!(value))
    }

    fn coastal_wallpaper_preview(&mut self, p: &mut Pen, file: &str, night: bool, area: R) -> bool {
        let w = (area.w * p.c.scale).round().max(1.0) as u32;
        let h = (area.h * p.c.scale).round().max(1.0) as u32;
        let key = format!("{w}x{h}/{night}/{file}");
        // several sizes are on the page at once; the one drawn last is at the end
        let kept = self.coastal_previews.iter().position(|item| item.key == key).map(|i| self.coastal_previews.remove(i));
        let item = kept.unwrap_or_else(|| {
            let (picture, bundled) = crate::desk::coastal::wallpaper(p.c.g, file, night, w, h);
            CoastalPreview { key, picture, bundled }
        });
        if self.coastal_previews.len() >= COASTAL_PREVIEWS { self.coastal_previews.remove(0); }
        self.coastal_previews.push(item);
        p.c.rect(area, 12.0, 0xFF152D4F);
        let preview = self.coastal_previews.last().expect("just added");
        if let Some(picture) = &preview.picture {
            p.c.clip_round(area, 12.0, |c| c.image(picture, area, 1.0));
        }
        preview.bundled
    }

    fn buddy_preview(&mut self, p: &mut Pen, k: &str) {
        if p.dry { p.row(stances_h(64.0) + 12.0); return; }
        let (custom, list) = (self.gb(p.cx, "buddies.customEnabled"), self.get(p.cx, "buddies.custom"));
        let ap = crate::buddy::appearance(&self.gs(p.cx, &format!("buddies.{k}.character")), custom, &list, &|f| self.gs(p.cx, &format!("buddies.{k}.{f}")), None);
        let shown = buddy_label(&self.gs(p.cx, &format!("buddies.{k}.name")), ap.cast.label).to_string();
        stances_box(p, &format!("On the bar: {shown}"), Some((&ap, &mut self.buddy_sprites[usize::from(k == "b")])), "", 64.0);
    }

    /// Create a buddy: one picture in, a pack folder out (see creator.rs). The preview comes first and follows every option.
    fn creator_page(&mut self, p: &mut Pen) {
        use crate::creator;
        p.h2("person_add", "Create a buddy", "");
        let image = self.gs(p.cx, "buddies.make.image");
        let clean = self.creator_opts(p.cx);
        // the clean-up runs only when the picture or an option changed, and only when the page is drawn for real
        if !p.dry && !image.is_empty() {
            creator::refresh(&mut self.creator_prev, p.c.g, &conf::pack_dir().join("images").join(&image), &clean.key(&image), &clean, &creator::preview_dir());
        }
        p.card(|p| {
            const MAX_H: f32 = 100.0;
            if p.dry { p.row(stances_h(MAX_H) + 12.0); return; }
            let prev = self.creator_prev.as_ref().filter(|v| !image.is_empty() && v.key == clean.key(&image));
            match prev.and_then(|v| v.pack.clone()) {
                Some(mut pk) => {
                    pk.height = (self.gn(p.cx, "buddies.make.height") as f32).clamp(crate::pack::MIN_H, crate::pack::MAX_H);
                    let ap = crate::buddy::Appearance { cast: crate::cast::from_pack(&pk), style: crate::cast::Hair::default(), trim: crate::cast::Trim::default(), pack: Some(std::sync::Arc::new(pk)) };
                    stances_box(p, "How he will look on the bar", Some((&ap, &mut self.creator_sprites)), "", MAX_H);
                }
                None => {
                    let msg = if image.is_empty() { "Choose a picture to see your buddy here".to_string() } else { prev.map_or("Working on it...".to_string(), |v| v.error.clone()) };
                    stances_box(p, "How he will look on the bar", None, &msg, MAX_H);
                }
            }
        });
        p.h2("image", "1. Picture", "");
        p.card(|p| {
            if let Some(r) = p.row(44.0) {
                let (w1, w2) = (chip_w(p.c, "Choose", true), chip_w(p.c, "Clear", true));
                p.left(r, "image", "Your picture", if image.is_empty() { "A PNG, JPG or WebP of the character. A plain background is fine, step 2 removes it" } else { "Picture chosen" }, w1 + w2 + 24.0);
                let mut x = r.x + r.w;
                if !image.is_empty() { x -= w2; let a = p.act(Act::Do("clear-buddy-image", "make".into())); ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("close"), "Clear", false); x -= 12.0; }
                x -= w1; let a = p.act(Act::Do("pick-image", "buddy-make".into()));
                ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("folder_open"), "Choose", false);
            }
        });
        p.h2("auto_fix_high", "2. Clean up", "");
        p.card(|p| {
            self.num(p, "buddies.make.clean", "Remove background", 0, creator::MAX_CLEAN, "ink_eraser");
            p.note("0 leaves the picture as it is. Raise it until the background is gone: it removes every pixel joined to a corner by a similar color, and keeps anything inside the character. A picture that is already transparent needs 0.", 12.0);
            self.sw(p, "buddies.make.trim", "Cut off the empty edges", "So his feet stand right on the bar", "crop");
            self.sw(p, "buddies.make.flip", "Mirror the picture", "Buddies face right. Switch this on if your picture faces left", "flip");
        });
        p.h2("height", "3. Size and name", "");
        p.card(|p| {
            self.num(p, "buddies.make.height", "Height on the bar", crate::pack::MIN_H as i64, crate::pack::MAX_H as i64, "height");
            if self.gn(p.cx, "buddies.make.height") > 54.0 { p.note("On a top bar a buddy is at most 54 px tall, because that is the room above the bar. On a bottom or side bar the full height shows.", 12.0); }
            self.text_ph(p, "buddies.make.name", "Name", "Shown in the Character list", "badge", "My buddy");
        });
        p.h2("record_voice_over", "4. Lines and moves", "");
        p.card(|p| {
            let mut bases = vec![(json!(""), "Neutral words".to_string())];
            bases.extend(crate::cast::CASTS.iter().map(|c| (json!(c.id), c.label.to_string())));
            self.pick(p, "buddies.make.base", bases, "Speaks like", "Whose lines and moves it borrows. Edit its buddy.json afterwards to write your own", "face", 190.0);
            self.pick(p, "buddies.make.special", opts(&[("orbs", "Orbs (Hollow Purple)"), ("beam", "Beam"), ("aura", "Aura"), ("none", "None")]), "Double-click move", "", "bolt", 190.0);
        });
        p.h2("save", "Save", "");
        p.card(|p| {
            if let Some(r) = p.row(44.0) {
                let w = chip_w(p.c, "Save buddy", true);
                p.left(r, "save", "Save as a buddy", "Makes a folder in the packs folder. It then shows up in Buddies > Character", w + 12.0);
                p.chip_right(r, Some("save"), "Save buddy", Act::Do("make-buddy", String::new()));
            }
        });
    }

    /// Two buddy slots on the bar. Slot 1 is the original `native.gojo` flag, slot 2 is `buddies.b.on`.
    fn buddies(&mut self, p: &mut Pen) {
        let custom = self.gb(p.cx, "buddies.customEnabled"); // feature flag, off by default
        let casts: Vec<(Value, String)> = crate::cast::all(&if custom { self.get(p.cx, "buddies.custom") } else { json!([]) }).into_iter().map(|(id, name)| (json!(id), name)).collect();
        let chatty = [("quiet", "Quiet"), ("normal", "Normal"), ("chatty", "Chatty")];
        for (k, title, on) in [("a", "Buddy 1", "native.gojo"), ("b", "Buddy 2", "buddies.b.on")] {
            p.h2("pets", title, "");
            p.card(|p| {
                self.buddy_preview(p, k);
                self.sw(p, on, "Show on the bar", "Turn the buddy off and it goes away", "visibility");
                self.pick(p, &format!("buddies.{k}.character"), casts.clone(), "Character", "Their look and what they say", "face", 190.0);
                self.text_ph(p, &format!("buddies.{k}.name"), "Name", "What their partner calls them", "badge", "Character's own name");
                self.seg(p, &format!("buddies.{k}.chatty"), &chatty, "Talks", "chat");
                self.sw(p, &format!("buddies.{k}.walk"), "Walks around", "Off: they stay where they are and only sit or stand", "directions_walk");
                for (f, label, ic) in [("hair", "Hair color", "brush"), ("shirt", "Shirt color", "checkroom"), ("pants", "Pants color", "styler"), ("eyes", "Eye color", "visibility")] {
                    let colors: Vec<(Value, String)> = COLORS.iter().map(|(h, n)| (json!(h), n.to_string())).collect();
                    self.pick(p, &format!("buddies.{k}.{f}"), colors, label, "", ic, 190.0);
                }
                let bun = vec![(json!(""), "Character's own".to_string()), (json!("yes"), "Yes".to_string()), (json!("no"), "No".to_string())];
                self.pick(p, &format!("buddies.{k}.bun"), bun, "Bun", "Hair tied up on top", "face_3", 190.0);
                if custom {
                let flag = |yes: &str| vec![(json!(""), "Character's own".to_string()), (json!("yes"), yes.to_string()), (json!("no"), "No".to_string())];
                self.pick(p, &format!("buddies.{k}.glasses"), flag("Yes"), "Glasses", "", "eyeglasses", 190.0);
                self.pick(p, &format!("buddies.{k}.ears"), flag("Yes"), "Cat ears", "", "pets", 190.0);
                let colors: Vec<(Value, String)> = COLORS.iter().map(|(h, n)| (json!(h), n.to_string())).collect();
                self.pick(p, &format!("buddies.{k}.skin"), colors, "Skin color", "", "palette", 190.0);
                let img = self.gs(p.cx, &format!("buddies.{k}.image"));
                let (w1, w2) = (chip_w(p.c, "Choose", true), chip_w(p.c, "Clear", true));
                let sub = if img.is_empty() { "A PNG with a transparent background replaces the drawn figure" } else { "Picture chosen. It replaces the drawn figure" };
                if let Some(r) = p.row_sub(40.0, "image", sub, 130.0 + w1 + w2 + 24.0) {
                    p.left(r, "image", "Use a picture", sub, 130.0 + w1 + w2 + 24.0);
                    let mut x = r.x + r.w;
                    if !img.is_empty() { x -= w2; let a = p.act(Act::Do("clear-buddy-image", k.into())); ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("close"), "Clear", false); x -= 12.0; }
                    x -= w1; let a = p.act(Act::Do("pick-image", format!("buddy-{k}")));
                    ui::chip(p.c, p.cx, x, r.y + 4.0, a, Some("folder_open"), "Choose", false);
                }
                }
                let mut styles = vec![(json!(""), "Character's own".to_string())];
                styles.extend(crate::cast::HAIR_STYLES.iter().map(|(v, n)| (json!(v), n.to_string())));
                self.pick(p, &format!("buddies.{k}.style"), styles, "Hairstyle", "Spiky, short, long or a mohawk", "content_cut", 190.0);
                let cur = self.gs(p.cx, &format!("buddies.{k}.character"));
                let saved = self.get(p.cx, "buddies.custom").as_array().and_then(|a| a.iter().find(|e| e["id"] == cur.as_str()).map(|e| e["name"].as_str().unwrap_or("").to_string()));
                if let Some((name, r)) = saved.filter(|_| custom).and_then(|n| p.row(40.0).map(|r| (n, r))) {
                    let (wr, wn) = (chip_w(p.c, "Remove", false), chip_w(p.c, "Rename", false));
                    p.left(r, "edit", "Saved buddy", "Rename it, or remove it from the list", 200.0 + wr + wn + 24.0);
                    p.chip_right(r, None, "Remove", Act::Do("remove-buddy", cur.clone()));
                    p.chip_right(R::new(r.x, r.y, r.w - wr - 12.0, r.h), None, "Rename", Act::Do("rename-buddy", format!("{k}:{cur}")));
                    self.field_ui(p, &format!("bname-{k}"), Some(&name), super::Kind::Plain, R::new(r.x + r.w - wr - wn - 24.0 - 200.0, r.y, 200.0, 40.0), "Buddy name", 17.0, false);
                }
            });
        }
        if custom { p.h2("person_add", "Create a new buddy", "");
        p.card(|p| {
            p.note("Customize a buddy above (name, colors, hairstyle, picture), then save it as a new character. Every saved character is in both slots' Character lists.", 12.0);
            for (k, title) in [("a", "Buddy 1"), ("b", "Buddy 2")] {
                if let Some(r) = p.row(44.0) {
                    p.left(r, "person_add", &format!("Save {title} as a new character"), "", 100.0);
                    p.chip_right(r, None, "Create", Act::Do("new-buddy", k.into()));
                }
            }
        }); }
        p.h2("folder", "Buddy packs", "");
        p.card(|p| {
            let w = chip_w(p.c, "Open folder", true);
            let sub = "A folder with a buddy.json and your pictures makes a character. See the README";
            if let Some(r) = p.row_sub(44.0, "folder_open", sub, w + 12.0) {
                p.left(r, "folder_open", "Packs folder", sub, w + 12.0);
                p.chip_right(r, Some("folder_open"), "Open folder", Act::Do("open-buddies", String::new()));
            }
            let found = crate::pack::scan();
            for (id, res) in &found {
                if let Some(r) = p.row(44.0) {
                    match res { Ok(pk) => p.left(r, "face", &pk.name, &pk.summary(), 0.0), Err(e) => p.left(r, "error", &format!("{id}: not used"), e, 0.0) }
                }
            }
            if found.is_empty() { p.note("No packs yet. Each folder in the packs folder shows up in the Character list above once its buddy.json is valid.", 12.0); }
        });
        p.h2("favorite", "Partners", "");
        p.card(|p| {
            self.sw(p, "buddies.pair", "Make them partners", "With both on, they walk to each other, face each other and trade lines", "group");
            self.seg(p, "buddies.primary", &[("a", "Buddy 1"), ("b", "Buddy 2")], "Primary buddy", "star");
            self.sw(p, "buddies.breaks", "Remind me to take breaks", "The primary buddy speaks up after a long stretch of work", "coffee");
            self.num(p, "buddies.breakMins", "Minutes of work between breaks", 1, 240, "timer");
            self.sw(p, "buddies.watch", "Comment on what I'm doing", "The primary buddy reacts to the app in front, like an editor, a video or a game", "visibility");
            p.note("Click a buddy to hear them speak, double-click to see their move, and drag to reposition them. When two buddies are enabled, only the primary buddy comments on the desktop and reminds you to take breaks. Turn on Quiet to mute a buddy's comments and chat.", 12.0);
        });
    }

    /// The speech model dropdown (Automatic, Windows' own, each Parakeet with its size, any other model folder found), with its
    /// description under it. Picking a Parakeet that isn't downloaded starts the download. When the chosen one is a Parakeet,
    /// a row below shows the download's progress with Cancel, or offers Delete (or Download again after a failure).
    fn speech_model(&mut self, p: &mut Pen) {
        use crate::bridge::listen::{progress, MODELS};
        let cur = self.gs(p.cx, "buddies.model");
        let paths: Vec<String> = MODELS.iter().map(|m| m.path().to_string_lossy().into_owned()).collect();
        let sel = MODELS.iter().zip(&paths).find(|(_, path)| **path == cur).map(|(m, _)| m);
        let mut opts = vec![(json!(""), "Automatic".to_string()), (json!("windows"), "Windows (built in)".to_string())];
        opts.extend(MODELS.iter().zip(&paths).map(|(m, path)| (json!(path), speech_option_label(m.name, m.mb, m.installed()))));
        opts.extend(crate::assist::speech_models().into_iter().filter(|(d, _)| !paths.contains(d)).map(|(d, n)| (json!(d), n)));
        let note = match (sel, cur.as_str()) {
            (Some(m), _) => m.note,
            (None, "windows") => "Needs no download. Less accurate than Parakeet",
            (None, "") => "Uses the first Parakeet model you have, otherwise Windows' own",
            _ => "A model folder you added",
        };
        self.pick(p, "buddies.model", opts, "Speech model", note, "model_training", 360.0);
        let Some(m) = sel else { return };
        let busy = self.busy == format!("speech-dl:{}", m.id);
        let (frac, status) = progress();
        let (sub, ic, label, act) = if busy { (status, "close", "Cancel", Act::Do("cancel-speech", String::new())) }
            else if m.installed() { (format!("On disk, {} MB. Deleting it switches back to Automatic", m.mb), "delete", "Delete", Act::Do("delete-speech", m.id.to_string())) }
            else { (format!("Not downloaded yet, {} MB", m.mb), "download", "Download", Act::Do("download-speech", m.id.to_string())) };
        let w = chip_w(p.c, "Download", true) + 12.0;
        if let Some(r) = p.row_sub(44.0, "storage", &sub, w) {
            p.left(r, "storage", "Model files", &sub, w);
            p.chip_right(r, Some(ic), label, act);
        }
        if busy {
            if let Some(r) = p.row(8.0) {
                p.c.rect(R::new(r.x, r.y + 2.0, r.w, 4.0), 2.0, p.col("secondaryContainer"));
                p.c.rect(R::new(r.x, r.y + 2.0, r.w * frac, 4.0), 2.0, p.col("primary"));
            }
        }
    }

    fn voice(&mut self, p: &mut Pen) {
        self.speech_output(p);
        self.voice_create(p);
        self.voice_library(p);
        p.h2("mic", "Voice commands", "");
        p.card(|p| {
            self.sw(p, "buddies.listen", "Talk to the primary buddy", "The hotkey (default Alt+B) records you and the buddy acts on what you say. Tap Right Alt twice to ask about your screen", "mic");
            self.sw(p, "buddies.wake", "Listen for a wake word", "Say \"Hey <wake word>, play ...\" or \"<wake word>, open ...\" without pressing anything. The microphone stays on, and what you say becomes text on this PC", "record_voice_over");
            if self.gb(p.cx, "buddies.wake") {
                let names = crate::assist::wake_names(&p.cx.cfg).join(" or ");
                self.text_ph(p, "buddies.wakeWord", "Wake word", "What you say after \"hey\". Empty: the buddy's name", "badge", &names);
            }
            self.seg_sub(p, "buddies.listenMode", &[("auto", "Auto"), ("toggle", "Toggle"), ("hold", "Hold")], "Dictation mode", "Auto stops when you stop talking. Toggle records until you press the hotkey again. Hold records while you hold the hotkey.", "keyboard_voice");
            self.sw(p, "buddies.allow.search", "Search the web", "\"search for ...\" opens a Google search in your browser", "search");
            self.sw(p, "buddies.allow.open", "Open apps and games", "\"open <name>\" starts a Start Menu app or a Steam game", "rocket_launch");
            self.sw(p, "buddies.allow.message", "Start messages", "\"message <name> saying ...\" opens the chat with the text ready. You press Enter to send", "chat");
            self.sw(p, "buddies.allow.media", "Control the player", "The AI may pause, resume or skip the current song. \"play ...\" opens a music search and is covered by Open apps and games", "play_arrow");
            self.sw(p, "buddies.allow.system", "Control the PC", "The AI may change volume, brightness and the wallpaper, switch Wi-Fi or Bluetooth, copy text to the clipboard, and lock the PC. Sleep, restart, shut down and sign out always ask first", "tune");
            self.sw(p, "buddies.listenAi", "Ask the AI for other requests", "Sends what you said to the sidebar's AI model. Off: only the phrases above work", "auto_awesome");
            self.sw(p, "buddies.screen", "Let the buddy see my screen", "\"where is ...\" or \"what's on my screen\" sends a picture of each monitor to the AI. Off: nothing is captured", "screenshot_monitor");
            if self.gb(p.cx, "buddies.screen") {
                // only models that can read images are offered; blank follows the sidebar's AI model
                let current = self.gs(p.cx, "buddies.screenModel");
                let vision = screen_model_choices(match &self.models { Load::Ready(m) => m.as_slice(), _ => &[] }, &current);
                self.pick(p, "buddies.screenModel", vision, "Screen help model", "Models that can't read images are hidden", "model_training", 260.0);
            }
            self.sw(p, "buddies.drive", "Let the buddy take over", "\"take over and ...\" or \"click ...\": the AI moves the mouse and types for one task", "smart_toy");
            if self.gb(p.cx, "buddies.drive") {
                p.note("After you say yes, the AI uses the screen help model. Esc, your mouse or your voice stops it. Needs screen help.", 12.0);
                self.num(p, "buddies.driveRounds", "Most steps per take-over", 1, 100, "format_list_numbered");
                self.num(p, "buddies.driveSecs", "Most seconds per take-over", 10, 900, "timer");
            }
            self.sw(p, "buddies.browser", "Let the buddy use a browser", "For tasks on websites: the AI clicks and types in its own Edge window, and the pages' text goes to the AI. Needs Node.js", "language");
            if self.gb(p.cx, "buddies.browser") {
                p.note("It asks before the first step of each request, and before anything that sends, buys or deletes. It has its own logins: log in to a site once in its window. Passwords are yours to type.", 12.0);
                self.sw(p, "buddies.bypass", "Bypass permissions", "No yes needed before the first step. It still asks before anything that sends, buys, deletes or presses Enter, and never types passwords", "lock_open");
            }
            self.sw(p, "buddies.autoMode", "Auto mode", "Commands, file changes, coding agents, checks, take-overs and a site's send, post or Enter run without asking. Anything that spends money, sleep, restart, shut down, and remote chats still ask", "bolt");
            let mut mics = vec![(json!(""), "Windows default".to_string())];
            mics.extend(crate::assist::mics().into_iter().map(|m| (json!(m), m)));
            self.pick(p, "buddies.mic", mics, "Microphone", "The one the buddy listens with", "mic", 260.0);
            self.sw(p, "buddies.echoCancel", "Echo cancellation", "Takes what your speakers play (music, the buddy's own voice) out of what the microphone hears. Not needed with headphones", "spatial_audio_off");
            self.sw(p, "buddies.denoise", "Noise suppression", "Takes fans, keys and room noise out with DeepFilterNet, on this PC. Uses a little CPU while the microphone is on", "noise_aware");
            self.speech_model(p);
            let w = chip_w(p.c, "Open folder", true);
            let sub = "Put another model folder (the one with tokens.txt) here and it shows up in the list above";
            if let Some(r) = p.row_sub(44.0, "folder_open", sub, w + 12.0) {
                p.left(r, "folder_open", "Speech models folder", sub, w + 12.0);
                p.chip_right(r, Some("folder_open"), "Open folder", Act::Do("open-speech", String::new()));
            }
            p.note("The people you can message are on the Contacts page. Voice needs the hotkey in GlazeWM's config; re-run install.ps1 to add it.", 12.0);
            p.note("Talk to the primary buddy with the hotkey (default Alt+B), or tap Right Alt twice to ask about what is on your screen. Say \"search for ...\", \"open ...\" with an app or game name, or \"message ... saying ...\" with a contact name. Contact names come from buddies.contacts in config.json. The message opens in the app, and you press Enter to send it.", 12.0);
        });
        self.voice_studio(p);
    }

    /// The voice library: built-in and custom voices. Each row previews the voice, puts it on Buddy A or B,
    /// and (custom voices) renames or deletes it. Changing a voice's look is not a thing here, so no preview.
    fn voice_library(&mut self, p: &mut Pen) {
        use crate::voice::{library, profile::{builtin_profiles, VoiceProfile}};
        let saved: Vec<Value> = self.get(p.cx, "voice.profiles").as_array().cloned().unwrap_or_default();
        let mut rows = builtin_profiles();
        rows.extend(saved.iter().filter_map(VoiceProfile::from_json));
        let a = library::effective(&self.gs(p.cx, "voice.buddies.a"), &self.gs(p.cx, "buddies.a.character"));
        let b = library::effective(&self.gs(p.cx, "voice.buddies.b"), &self.gs(p.cx, "buddies.b.character"));
        p.h2("library_music", "Voice library", "");
        p.card(|p| {
            for v in &rows { self.voice_row(p, v, &a, &b); }
        });
    }

    fn voice_row(&mut self, p: &mut Pen, v: &crate::voice::profile::VoiceProfile, a: &str, b: &str) {
        use crate::voice::library;
        let custom = !v.id.starts_with("builtin:");
        let title = if custom { v.name.clone() } else { cap(&v.name) };
        let who = match (v.id == a, v.id == b) {
            (true, true) => " · Buddy A and B",
            (true, false) => " · Buddy A",
            (false, true) => " · Buddy B",
            _ => "",
        };
        let sub = format!("{}{who}", library::provider_note(v, &|id| crate::voice::installed(id)));
        let mut chips: Vec<(&'static str, &str, Act)> = vec![
            ("play_arrow", "Preview", Act::Do("voice-preview", v.id.clone())),
            ("person", "Buddy A", Act::Do("voice-assign", format!("a:{}", v.id))),
            ("person", "Buddy B", Act::Do("voice-assign", format!("b:{}", v.id))),
        ];
        if custom { chips.push(("delete", "Delete", Act::Do("voice-delete", v.id.clone()))); }
        // a recording with no voice on the provider speaking now can be cloned for it
        let unbound = crate::voice::active_provider().is_none_or(|a| v.binding_for(a).is_none());
        if v.reference.is_some() && unbound { chips.insert(0, ("auto_awesome", "Clone", Act::Do("voice-clone", v.id.clone()))); }
        let width: f32 = chips.iter().map(|c| chip_w(p.c, c.1, true) + 6.0).sum();
        if let Some(mut r) = p.row_sub(44.0, "record_voice_over", &sub, width) {
            p.left(r, "record_voice_over", &title, &sub, width);
            for (ic, label, act) in chips.into_iter().rev() {
                let w = p.chip_right(r, Some(ic), label, act);
                r.w -= w + 6.0;
            }
        }
        if custom {
            if let Some(r) = p.row(40.0) {
                let w = 260.0f32.min(p.w * 0.6);
                let dy = (r.h - 40.0) / 2.0;
                p.left(r, "edit", "Name", "Press Enter to save a new name", w);
                let key = format!("vname-{}", v.id);
                self.field_ui(p, &key, Some(&v.name), super::Kind::Plain, R::new(r.x + r.w - w, r.y + dy, w, 40.0), "Name", 17.0, false);
            }
        }
        if custom {
            // speed and model only where the provider has them
            let mut items = vec![];
            if let Some(b) = v.bindings.first() {
                if crate::voice::provider_caps(&b.provider).is_some_and(|c| c.voice.speed) {
                    for (label, s) in [("Slower", 0.85f32), ("Normal", 1.0), ("Faster", 1.2)] {
                        let sel = (v.settings.speed - s).abs() < 0.001;
                        items.push((format!("Speed: {label}"), None, sel, Act::Do("voice-speed", format!("{}:{s}", v.id))));
                    }
                }
                for m in crate::voice::models_for(&b.provider) {
                    let sel = b.model.as_deref() == Some(*m);
                    items.push((m.to_string(), None, sel, Act::Do("voice-model", format!("{}:{}:{m}", v.id, b.provider))));
                }
            }
            if !items.is_empty() { p.chips(items); }
        }
    }

    /// Custom Voice Studio, from a recording: check it, write down what is said, keep it. A kept recording
    /// waits until a provider that can clone is installed. Recording from the microphone is not offered yet.
    fn voice_studio(&mut self, p: &mut Pen) {
        use crate::voice::reference;
        let d = reference::draft();
        let cloners = crate::voice::cloning_providers();
        p.h2("graphic_eq", "Create from a recording", "");
        p.card(|p| {
            p.tag("Recording", "A WAV file of 3 to 120 seconds, 16 kHz or more, of a voice you have permission to use");
            let note = if d.note.is_empty() { "No recording chosen".to_string() } else { d.note.clone() };
            let recording = crate::voice::record::recording();
            let w = chip_w(p.c, "Choose recording", true) + chip_w(p.c, "Record", true) + 18.0
                + if d.path.is_some() { chip_w(p.c, "Discard", true) + 6.0 } else { 0.0 };
            if let Some(mut r) = p.row_sub(44.0, "audio_file", &note, w) {
                p.left(r, "audio_file", if recording { "Recording from the microphone" } else { "Recording" }, &note, w);
                let mut chips: Vec<(&str, &str, Act)> = vec![
                    if recording { ("stop", "Stop recording", Act::Do("voice-rec-stop", String::new())) } else { ("mic", "Record", Act::Do("voice-rec-start", String::new())) },
                    ("folder_open", "Choose recording", Act::Do("voice-pick-ref", String::new())),
                ];
                if d.path.is_some() { chips.insert(0, ("delete", "Discard", Act::Do("voice-discard", String::new()))); }
                for (ic, label, act) in chips.into_iter().rev() {
                    let cw = p.chip_right(r, Some(ic), label, act);
                    r.w -= cw + 6.0;
                }
            }
            p.tag("What is said in the recording", "Type it exactly as spoken");
            if let Some(r) = p.row(40.0) {
                self.field_ui(p, "ref-transcript", None, super::Kind::Plain, R::new(r.x, r.y + (r.h - 40.0) / 2.0, r.w, 40.0), "Transcript", 17.0, false);
            }
            p.tag("Name", "");
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Keep recording", true);
                let fw = (r.w - w - 12.0).max(40.0);
                self.field_ui(p, "ref-name", None, super::Kind::Plain, R::new(r.x, r.y + (r.h - 40.0) / 2.0, fw, 40.0), "Name for the voice", 17.0, false);
                p.chip_right(r, Some("save"), "Keep recording", Act::Do("voice-save-ref", String::new()));
            }
            let line = if cloners.is_empty() {
                "Cloning needs a provider that can clone voices. None is installed yet, so a kept recording waits for one.".to_string()
            } else {
                format!("Clone a kept recording from the library above. Cloning provider: {}", cloners.join(", "))
            };
            p.note(&line, 12.0);
        });
    }

    /// Makes a custom voice: a provider voice, a speed and a name. Cloning from a recording is not offered yet,
    /// since no provider here can clone.
    fn voice_create(&mut self, p: &mut Pen) {
        use crate::voice::library;
        let d = library::draft();
        let voices = crate::voice::provider_voices(&d.provider);
        p.h2("record_voice_over", "Browse voices", "");
        p.card(|p| {
            p.tag("Provider", "");
            let providers = [("windows", "Windows"), ("piper", "Piper"), ("kokoro", "Kokoro"), ("openai", "OpenAI"), ("elevenlabs", "ElevenLabs"), ("endpoint", "Custom endpoint")].iter()
                .map(|(id, label)| (label.to_string(), None, d.provider == *id, Act::Do("voice-draft-provider", id.to_string())))
                .collect();
            p.chips(providers);
            if voices.is_empty() {
                p.note("No voices available. Check the provider setup in Speech output.", 12.0);
            } else {
                let label = "Preview voice";
                let chip = chip_w(p.c, label, true);
                let picker = 230.0;
                let gap = 8.0;
                let controls = picker + gap + chip;
                let sub = "Listen before saving";
                p.tag("Voice", sub);
                if let Some(r) = p.row_sub(44.0, "record_voice_over", sub, controls) {
                    p.left(r, "record_voice_over", "Voice", sub, controls);
                    let options = library::choices(&voices).into_iter().map(|(id, name)| (json!(id), name)).collect();
                    let field = R::new(r.x + r.w - controls, r.y + (r.h - 40.0) / 2.0, picker, 40.0);
                    self.select_box(p, super::DRAFT_VOICE, options, field);
                    p.chip_right(r, Some("play_arrow"), label, Act::Do("voice-draft-preview", String::new()));
                }
            }
            p.tag("Speed", "");
            let speeds = [("Slower", 0.85f32), ("Normal", 1.0), ("Faster", 1.2)].iter()
                .map(|(label, s)| (label.to_string(), None, (d.speed - s).abs() < 0.001, Act::Do("voice-draft-speed", s.to_string())))
                .collect();
            p.chips(speeds);
            p.tag("Save to Voice library", "Assign a saved voice to a Buddy from the library");
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Save voice", true);
                let fw = (r.w - w - 12.0).max(40.0);
                self.field_ui(p, "voice-name", None, super::Kind::Plain, R::new(r.x, r.y + (r.h - 40.0) / 2.0, fw, 40.0), "Name for the voice", 17.0, false);
                p.chip_right(r, Some("add"), "Save voice", Act::Do("voice-add", String::new()));
            }
        });
    }

    /// Where spoken replies come from: the provider picker, each provider's install state, and a test.
    /// The picker changes behaviour only (no look), so it has no preview. Installs show their size first.
    fn speech_output(&mut self, p: &mut Pen) {
        p.h2("record_voice_over", "Speech output", "");
        p.card(|p| {
            let opts = vec![
                (json!("windows"), "Windows voice (built in)".to_string()),
                (json!("piper"), "Piper (local voices)".to_string()),
                (json!("kokoro"), "Kokoro (local voices)".to_string()),
                (json!("openai"), "OpenAI (cloud voices)".to_string()),
                (json!("elevenlabs"), "ElevenLabs (cloud voices, cloning)".to_string()),
                (json!("endpoint"), "Custom endpoint".to_string()),
            ];
            self.pick(p, "voice.provider", opts, "Voice provider", "Used when your Buddies speak", "record_voice_over", 260.0);
            let browse = "Browse voices";
            let sub = "Listen to voices before saving one";
            let w = chip_w(p.c, browse, true) + 12.0;
            if let Some(r) = p.row_sub(44.0, "library_music", sub, w) {
                p.left(r, "library_music", "Find a voice", sub, w);
                p.chip_right(r, Some("play_arrow"), browse, Act::Do("voice-browse", self.gs(p.cx, "voice.provider")));
            }
            let piper_update = (crate::voice::installed("piper") && !crate::voice::jarvis_installed()).then(|| {
                let mb = crate::voice::download_bytes("piper").map(|b| (b as f64 / 1_048_576.0).round() as u64).unwrap_or(0);
                format!("JARVIS available. {mb} MB download")
            });
            local_files_row(p, "piper", "Piper files", "Installed. Voices: Lessac and JARVIS", piper_update);
            local_files_row(p, "kokoro", "Kokoro files", "Installed. 28 English voices, US and UK", None);
            let (sub, ic) = if crate::voice::openai_key_saved() { ("Key saved. Billed per character by OpenAI", "key") }
                else { ("Add an OpenAI API key under Services first", "key_off") };
            if let Some(r) = p.row_sub(44.0, ic, sub, 0.0) { p.left(r, ic, "OpenAI voices", sub, 0.0); }
            let status = crate::voice::status();
            if !status.is_empty() { p.note(&status, 12.0); }
            p.tag("Custom endpoint", "An OpenAI-compatible speech server. Its key, if it needs one, is on the Services page");
            self.text(p, "voice.endpoint.url", "Address", "https://... or http://localhost", "link");
            self.text(p, "voice.endpoint.model", "Model", "Sent with each request, e.g. tts-1", "model_training");
            self.text(p, "voice.endpoint.voices", "Voices", "Names separated by commas", "record_voice_over");
            let sub = "Plays one sentence with the chosen provider";
            let w = chip_w(p.c, "Test voice", true) + 12.0;
            if let Some(r) = p.row_sub(44.0, "volume_up", sub, w) {
                p.left(r, "volume_up", "Test", sub, w);
                p.chip_right(r, Some("play_arrow"), "Test voice", Act::Do("voice-test", String::new()));
            }
        });
    }

    fn services(&mut self, p: &mut Pen) {
        let keys = match &self.keys { Load::Ready(k) => Some(k.clone()), _ => None };
        let current_model = self.gs(p.cx, "ai.model");
        let models: Vec<(Value, String)> = match &self.models {
            Load::Ready(m) if !m.is_empty() => m.iter().map(|(i, n)| (json!(i), n.clone())).collect(),
            _ => vec![(json!(current_model), current_model.clone())],
        };
        p.h2("neurology", "AI", "");
        p.card(|p| {
            self.sw(p, "ai.claudeCli", "Use my Claude subscription", "Adds Claude Haiku, Sonnet and Opus through Claude Code, no API key. Needs the claude command, signed in. Counts against your plan", "workspace_premium");
            self.sw(p, "ai.verify", "Check its work", "When a step can't report whether it worked (a click, a link, a message, a code edit), the buddy checks with read-only tools before it answers: it looks at the screen, reads the file or runs the project's check", "fact_check");
            self.sw(p, "ai.memory", "Remember things", "Buddy keeps the facts you ask it to remember, on this PC only, and recalls them when they fit. Passwords and account numbers are never kept", "psychology");
            if self.get(p.cx, "ai.memory").as_bool().unwrap_or(true) {
                self.sw(p, "ai.learn", "Learn from what I say", "Also keeps facts you mention, like \"my sister is called Lina\", and the projects you name. Only from this PC, never from remote chats", "hearing");
                self.memory_list(p);
            }
            self.task_list(p);
            self.text_ph(p, "buddies.developerWorkspace", "Developer workspace", "A project folder the buddy may read, check and edit. Empty: developer tools off. Edits ask first and keep a backup", "folder_code", "C:\\path\\to\\project");
            if let Some(r) = p.row(44.0) {
                p.left(r, "science", "Make a test project", "Creates a small Rust project in Zor UI's data folder and uses it as the workspace", 80.0);
                p.chip_right(r, None, "Create", Act::Do("dev-workspace", String::new()));
            }
            self.sw(p, "ai.nativeTools","Native tool calling (Claude)", "Claude picks the buddy's tools through the API, and sees their results. Only with a Claude model and the browser off. Off keeps the JSON protocol", "build");
            let strong: Vec<(Value, String)> = std::iter::once((json!(""), "Off".to_string())).chain(models.iter().cloned()).collect();
            self.pick(p, "ai.model", models, "Default model", "Used by the sidebar and the buddies. Ollama models appear when Ollama is running", "model_training", 260.0);
            self.slider(p, "ai.temperature", "Temperature", Sl { min: 0.0, max: 2.0, step: 0.1, fmt: Fmt::Fixed1 }, "thermostat");
            self.pick(p, "ai.fallback1", strong.clone(), "First fallback model", "Tried if the model above fails before any tool runs. Off: none", "swap_horiz", 260.0);
            self.pick(p, "ai.fallback2", strong.clone(), "Second fallback model", "Tried if the first fallback fails the same way. Off: none", "swap_horiz", 260.0);
            self.pick(p, "ai.strongModel", strong,"Model for multi-step requests", "Used when a request has several steps, like compare and then. Off uses the default model", "model_training", 260.0);
            if let Some(r) = p.row(80.0) {
                p.left(R::new(r.x, r.y, r.w, 40.0), "description", "System prompt", "Leave empty for the default", 300.0);
                let init = self.gs(p.cx, "ai.systemPrompt");
                self.field_ui(p, "ai.systemPrompt", Some(&init), super::Kind::Text { list: false }, R::new(r.x + r.w - 300.0, r.y, 300.0, 80.0), "", 17.0, false);
            }
            for (id, name) in KEY_PROVIDERS {
                let Some(r) = p.row(40.0) else { continue };
                let has = keys.as_ref().is_some_and(|k| k[id] == true);
                let status = if keys.is_none() { "…" } else if has { "Key saved (encrypted with Windows DPAPI)" } else { "No key" };
                let wsave = chip_w(p.c, "Save", false);
                p.left(r, "key", "", "", 240.0 + 12.0 + wsave + if has { 48.0 } else { 0.0 });
                // the status line replaces `small`, in the "ok" / "warn" colours
                let (h1, h2) = (13.5 * LH, 12.0 * LH);
                let top = r.y + (r.h - h1 - h2) / 2.0;
                p.c.text(name, R::new(r.x + 32.0, top, 300.0, h1), txt(13.5, 400), p.col("onSurface"), Align::Left);
                p.c.text(status, R::new(r.x + 32.0, top + h1, 300.0, h2), txt(12.0, 400), p.col(if has { "primary" } else { "onSurfaceVariant" }), Align::Left);
                let mut right = r.x + r.w;
                if has {
                    let a = p.act(Act::Do("clear-key", id.into()));
                    ui::icon_btn(p.c, p.cx, R::new(right - 36.0, r.y + 2.0, 36.0, 36.0), a, "delete", IconKind::Plain, 20.0, false);
                    right -= 48.0;
                }
                let a = p.act(Act::Do("save-key", id.into()));
                ui::chip(p.c, p.cx, right - wsave, r.y + 4.0, a, None, "Save", false);
                let ph = if has { "••••••••  (enter to replace)" } else { "Paste API key" };
                self.field_ui(p, &format!("key-{id}"), None, super::Kind::Secret, R::new(right - wsave - 12.0 - 240.0, r.y, 240.0, 40.0), ph, 17.0, false);
            }
        });
        // every scheduled job of every conversation, desktop and Discord. A list with two buttons per row, not a look setting: no preview.
        p.h2("schedule", "Scheduled jobs", "");
        p.card(|p| self.job_rows(p));
        // the Discord bot, only in the build that has it. Its token goes in the same secret store as the keys above, through the same
        // save-key and clear-key actions. The switch and the token are not looks, so this card has no preview.
        #[cfg(feature = "discord")]
        {
            use crate::messaging::discord::TOKEN_SECRET;
            p.h2("forum", "Discord", "");
            p.card(|p| {
                self.sw(p, "remote.discord.enabled", "Chat with the buddy on Discord", "Direct messages from a paired account reach the buddy, and its answers come back there", "forum");
                let status = crate::messaging::discord::status();
                if let Some(r) = p.row_sub(44.0, "info", &status, 0.0) { p.left(r, "info", "Bot status", &status, 0.0); }
                if let Some(r) = p.row(40.0) {
                    // the token row, laid out as the key rows above
                    let wsave = chip_w(p.c, "Save", false);
                    p.left(r, "key", "Bot token", "", 240.0 + 12.0 + wsave + 48.0);
                    let mut right = r.x + r.w;
                    let a = p.act(Act::Do("clear-key", TOKEN_SECRET.into()));
                    ui::icon_btn(p.c, p.cx, R::new(right - 36.0, r.y + 2.0, 36.0, 36.0), a, "delete", IconKind::Plain, 20.0, false);
                    right -= 48.0;
                    let a = p.act(Act::Do("save-key", TOKEN_SECRET.into()));
                    ui::chip(p.c, p.cx, right - wsave, r.y + 4.0, a, None, "Save", false);
                    self.field_ui(p, &format!("key-{TOKEN_SECRET}"), None, super::Kind::Secret, R::new(right - wsave - 12.0 - 240.0, r.y, 240.0, 40.0), "Paste bot token", 17.0, false);
                }
                // pairing: a code to send from the account, then the paired accounts, each one revocable
                use crate::messaging::{pairing, DISCORD};
                let sub = match pairing::active_code(std::time::Instant::now()) {
                    Some((code, secs)) => format!("Send {code} to the bot in a direct message. It expires in {} min", secs.div_ceil(60)),
                    None => "Make a code, then send it to the bot in a direct message".to_string(),
                };
                let w = chip_w(p.c, "New code", true) + 12.0;
                if let Some(r) = p.row_sub(44.0, "link", &sub, w) {
                    p.left(r, "link", "Pair an account", &sub, w);
                    p.chip_right(r, Some("add"), "New code", Act::Do("discord-pair", String::new()));
                }
                let paired = pairing::paired(DISCORD);
                if paired.is_empty() { p.note("No account is paired. Only paired accounts reach the buddy", 12.0); }
                for id in paired {
                    let ids = id.to_string();
                    let w = chip_w(p.c, "Revoke", true) + 12.0;
                    if let Some(r) = p.row_sub(44.0, "person", "", w) {
                        p.left(r, "person", "Paired account", &ids, w);
                        p.chip_right(r, Some("link_off"), "Revoke", Act::Do("discord-revoke", ids));
                    }
                }
            });
        }
        // saved Claude Code logins; Idle means Claude Code isn't installed. No look setting here, so no preview.
        if !matches!(self.claude, Load::Idle) {
            let rows = match &self.claude { Load::Ready(v) => v["accounts"].as_array().cloned().unwrap_or_default(), _ => vec![] };
            p.h2("manage_accounts", "Claude accounts", "");
            p.card(|p| {
                for a in &rows {
                    let n = a["n"].as_u64().unwrap_or(0);
                    let ns = n.to_string();
                    let email = a["email"].as_str();
                    let title = match email {
                        Some(e) if a["default"] == true => format!("{e} (default)"),
                        Some(e) => e.to_string(),
                        None => "Default (not signed in)".to_string(),
                    };
                    let active = a["active"] == true;
                    let (chip, act) = if active { ("Active", Act::Do("noop", String::new())) }
                        else if a["dead"] == true || email.is_none() { ("Sign in", Act::Do("claude-relogin", ns.clone())) }
                        else { ("Use", Act::Do("claude-switch", ns.clone())) };
                    // the delete control: an icon that arms a "Remove?" chip (second click removes), none for the default
                    let armed_now = n > 0 && super::armed(&self.claude_arm, &ns, crate::hub::now_ms());
                    let del = if n == 0 { 0.0 } else if armed_now { chip_w(p.c, "Remove?", false) + 12.0 } else { 48.0 };
                    let wchip = chip_w(p.c, chip, false);
                    let sub = crate::bridge::claude_acct::summary(a);
                    let Some(r) = p.row_sub(44.0, "person", &sub, wchip + del) else { continue };
                    p.left(r, "person", &title, &sub, wchip + del);
                    let mut end = r.x + r.w;
                    if n > 0 && armed_now {
                        let w = chip_w(p.c, "Remove?", false);
                        let act = p.act(Act::Do("claude-remove", ns.clone()));
                        ui::chip(p.c, p.cx, end - w, r.y + 8.0, act, None, "Remove?", false);
                    } else if n > 0 {
                        let act = p.act(Act::Do("claude-arm", ns.clone()));
                        ui::icon_btn(p.c, p.cx, R::new(end - 36.0, r.y + 4.0, 36.0, 36.0), act, "delete", IconKind::Plain, 20.0, false);
                    }
                    end -= del;
                    let act = p.act(act);
                    ui::chip(p.c, p.cx, end - wchip, r.y + 8.0, act, None, chip, active);
                }
                self.sw(p, "claude.autoSwitch", "Switch automatically", "When the active login nears its limit, the next one with room takes over. A banner gives you 20 seconds to click it and cancel", "sync_alt");
                if self.get(p.cx, "claude.autoSwitch") == true {
                    self.slider(p, "claude.threshold", "Switch at", Sl { min: 50.0, max: 100.0, step: 5.0, fmt: Fmt::PctInt }, "speed");
                }
                self.sw(p, "claude.restartSessions", "Restart open sessions when switching", "Each idle Claude session is stopped and resumed in a new window with the new account. Busy ones follow when they finish. Sessions in Orca are left to Orca", "restart_alt");
                let sub = "Resumes each open Claude session with the account in use now";
                let wnow = chip_w(p.c, "Restart now", false);
                if let Some(r) = p.row_sub(44.0, "restart_alt", sub, wnow + 12.0) {
                    p.left(r, "restart_alt", "Restart open sessions", sub, wnow + 12.0);
                    let act = p.act(Act::Do("claude-restart", String::new()));
                    ui::chip(p.c, p.cx, r.x + r.w - wnow, r.y + 8.0, act, None, "Restart now", false);
                }
                let sub = "Opens a terminal to sign in. The account appears here once signed in";
                let wadd = chip_w(p.c, "Add account", false);
                if let Some(r) = p.row_sub(44.0, "person_add", sub, wadd + 12.0) {
                    p.left(r, "person_add", "Add an account", sub, wadd + 12.0);
                    let act = p.act(Act::Do("claude-add", String::new()));
                    ui::chip(p.c, p.cx, r.x + r.w - wadd, r.y + 8.0, act, None, "Add account", false);
                }
                p.note("Switching applies to terminals opened afterwards. Open Claude sessions keep their account.", 12.0);
            });
        }
    }

    fn keys(&mut self, p: &mut Pen) {
        let cfg = self.keys_cfg(p.cx);
        let rec = self.rec.clone();
        let m = keymap::mod_name(&cfg);
        let conflicts = detect_key_conflicts(&cfg);
        if !conflicts.is_empty() {
            p.h2("warning", "Conflicting keybindings", "");
            p.card(|p| {
                let note = format!("{} duplicate key combination(s) detected across actions. Resolve conflicts below so actions do not collide.", conflicts.len());
                p.note(&note, 13.0);
            });
        }
        for (n, (ic, group)) in keymap::GROUPS.iter().enumerate() {
            p.h2(ic, group, if n == 0 { "Click a key, then press a combo or tap a modifier twice. Esc cancels" } else { "" });
            p.card(|p| {
                for b in keymap::BINDS.iter().filter(|b| b.group == *group) {
                    let raw_keys = keymap::keys_of(&cfg, b);
                    let has_conflict = raw_keys.iter().any(|k| conflicts.contains_key(&k.trim().to_lowercase()));
                    let labels: Vec<String> = raw_keys.into_iter().enumerate()
                        .map(|(i, k)| if rec.as_ref().is_some_and(|r| r.0 == b.id && r.1 == i) { "Press a key…".to_string() } else { k }).collect();
                    let reset = keymap::changed(&cfg, b);
                    let conflict_label = "Conflict";
                    let cw = if has_conflict { chip_w(p.c, conflict_label, true) + 6.0 } else { 0.0 };
                    let right: f32 = labels.iter().map(|l| chip_w(p.c, l, false) + 6.0).sum::<f32>() + if reset { chip_w(p.c, "", true) + 6.0 } else { 0.0 } + cw;
                    if let Some(mut r) = p.row(40.0) {
                        p.left(r, if has_conflict { "warning" } else { "" }, b.label, "", right);
                        if reset { let w = p.chip_right(r, Some("restart_alt"), "", Act::Do("key-reset", b.id.to_string())); r.w -= w + 6.0; }
                        if has_conflict {
                            let chip_width = chip_w(p.c, conflict_label, true);
                            let cr = R::new(r.x + r.w - chip_width, r.y + (r.h - 24.0) / 2.0, chip_width, 24.0);
                            p.c.rect(cr, 12.0, p.col("errorContainer"));
                            p.c.text("Conflict", cr, txt(11.0, 500), p.col("onErrorContainer"), Align::Center);
                            r.w -= chip_width + 6.0;
                        }
                        for (i, l) in labels.iter().enumerate().rev() {
                            let w = p.chip_right(r, None, l, Act::Do("key-rec", format!("{}:{i}", b.id)));
                            r.w -= w + 6.0;
                        }
                    }
                }
                if *group == "Workspaces" {
                    for (k, d) in [(format!("{m}+1…0"), "Go to workspace 1–10"), (format!("{m}+Shift+1…0"), "Send the window to workspace 1–10")] {
                        if let Some(r) = p.row(40.0) {
                            let w = p.c.g.measure(&k, txt(13.0, 400)).0.ceil() + 16.0;
                            p.left(r, "", d, "", w);
                            let kr = R::new(r.x + r.w - w, r.y + (r.h - 24.0) / 2.0, w, 24.0);
                            p.c.rect(kr, 6.0, p.col("surfaceContainer"));
                            p.c.text(&k, R::new(kr.x + 8.0, kr.y, kr.w, kr.h), txt(13.0, 400), p.col("onSurface"), Align::Left);
                        }
                    }
                }
            });
        }
        p.lead_gap(12.0);
        let note = "Fixed: Ctrl+PgUp / PgDn switch tabs in a sidebar or here, Esc closes a sidebar or this window. Games are left alone by GlazeWM (window rule in %USERPROFILE%\\.glzr\\glazewm\\config.yaml).";
        let h = p.c.g.measure_wrapped(note, txt(14.0, 400), p.w - 8.0).ceil();
        if p.show(h) { p.c.para(note, R::new(p.x + 4.0, p.y, p.w - 8.0, h), txt(14.0, 400), p.col("onSurfaceVariant"), Align::Left); }
        p.y += h + 12.0;
    }

    fn usage(&mut self, p: &mut Pen) {
        let (me, kids) = crate::perf::processes();
        let parts = crate::perf::parts();
        let row = |p: &mut Pen, ic: &str, label: &str, sub: &str, value: String, frac: f32| {
            if let Some(r) = p.row(40.0) {
                let vw = p.c.g.measure(&value, txt(13.0, 500)).0.ceil() + 4.0;
                p.left(r, ic, label, sub, vw);
                p.c.text(&value, R::new(r.x + r.w - vw, r.y, vw, r.h - 6.0), txt(13.0, 500), p.col("onSurface"), Align::Right);
                let bar = R::new(r.x, r.y + r.h - 4.0, r.w, 3.0);
                p.c.rect(bar, 1.5, alpha(p.col("onSurface"), 0.08));
                p.c.rect(R::new(bar.x, bar.y, (bar.w * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 3.0 } else { 0.0 }), bar.h), 1.5, p.col("primary"));
            }
        };
        let kids_ws: u64 = kids.iter().map(|k| k.ws).sum();
        let kids_cpu = kids.iter().fold(0.0f32, |a, k| a + k.cpu);
        p.h2("memory", "Zor UI", "CPU is the share of one core. Updates every second");
        p.card(|p| {
            row(p, "memory", "Memory", "Working set of zorui.exe", crate::perf::mb(me.ws), me.ws as f32 / (600u64 << 20) as f32);
            row(p, "database", "Private memory", "Committed to the app alone", crate::perf::mb(me.private), me.private as f32 / (600u64 << 20) as f32);
            row(p, "speed", "CPU", "All windows and background work", format!("{:.1}%", me.cpu), me.cpu / 100.0);
            row(p, "terminal", "Helper programs", &format!("{} running (scripts, bridge, tools)", kids.len()), format!("{} · {:.1}%", crate::perf::mb(kids_ws), kids_cpu), kids_cpu / 100.0);
        });
        p.h2("dashboard", "Parts", "Drawing time and pixel buffers of each part");
        p.card(|p| {
            if parts.is_empty() { p.note("Nothing has drawn yet.", 12.0); }
            let top = parts.iter().map(|x| x.cpu).fold(0.1f32, f32::max);
            for x in &parts {
                let sub = format!("{} window{} · {:.0} frames/s · {} buffer", x.windows, if x.windows == 1 { "" } else { "s" }, x.fps, crate::perf::mb(x.bytes));
                row(p, "widgets", &x.name, &sub, format!("{:.2}%", x.cpu), x.cpu / top);
            }
        });
        p.h2("terminal", "Helper programs", "Started by Zor UI");
        p.card(|p| {
            if kids.is_empty() { p.note("None running right now.", 12.0); }
            let top = kids.iter().map(|k| k.ws).max().unwrap_or(1).max(1) as f32;
            for k in &kids {
                row(p, "terminal", &k.name, &format!("pid {}", k.pid), format!("{} · {:.1}%", crate::perf::mb(k.ws), k.cpu), k.ws as f32 / top);
            }
        });
    }

    fn about(&mut self, p: &mut Pen) {
        p.h2("info", "About", "");
        p.card(|p| {
            let w = chip_w(p.c, "zor-ui", true);
            let sub = "A native shell for GlazeWM on Windows: bar, Dynamic Island, sidebars, buddies, dock. Some parts are ported from end4-pC by pctrade (GPL-3.0)";
            if let Some(r) = p.row_sub(40.0, "", sub, w) {
                p.left(r, "", "Zor UI", sub, w);
                p.chip_right(r, Some("open_in_new"), "Credit: end4-pC", Act::Do("url", "https://github.com/pctrade/end4-pC".into()));
            }
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Open", true);
                p.left(r, "", "Windows settings", "", w);
                p.chip_right(r, Some("settings"), "Open", Act::Do("winsettings", String::new()));
            }
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Check", true);
                p.left(r, "", "Updates", &format!("Version {}. Installs a newer release if there is one", env!("CARGO_PKG_VERSION")), w);
                p.chip_right(r, Some("update"), "Check", Act::Do("update", String::new()));
            }
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Edit", true);
                p.left(r, "", "Config file", if p.cx.cfg.str("scriptsDir").is_empty() { "" } else { "%USERPROFILE%\\.glzr\\zor-ui\\config.json" }, w);
                p.chip_right(r, Some("edit"), "Edit", Act::Do("editcfg", String::new()));
            }
            if let Some(r) = p.row(40.0) {
                let w = chip_w(p.c, "Quit", true);
                p.left(r, "", "Quit", "Exit Zor UI and GlazeWM", w);
                p.chip_right(r, Some("power_settings_new"), "Quit", Act::Do("quit", String::new()));
            }
        });
    }

    // ------------------------------------------------------------ pieces

    /// The theme script overwrites the preview at the same path when the wallpaper changes.
    fn wallpaper_preview(&mut self, g: &crate::gfx::Gfx, scale: f32, path: &Path, r: R) -> Option<&tiny_skia::Pixmap> {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
        let w = (r.w * scale).round() as u32;
        let h = (r.h * scale).round() as u32;
        if !self.wallpaper_preview.as_ref().is_some_and(|preview| {
            preview.modified == modified && preview.image.width() == w && preview.image.height() == h
        }) {
            // A paint can race with the writer. Retry failed decodes on the next paint.
            let image = g.load_image(path, w, h)?;
            self.wallpaper_preview = Some(WallpaperPreview { modified, image });
        }
        self.wallpaper_preview.as_ref().map(|preview| &preview.image)
    }

    /// The cover-cropped picture at `path` decoded for a `w` x `h` CSS px box (cached), if it exists and decodes.
    pub fn pic(&mut self, g: &crate::gfx::Gfx, scale: f32, path: &std::path::Path, w: f32, h: f32) -> Option<&tiny_skia::Pixmap> {
        let (pw, ph) = ((w * scale).round() as u32, (h * scale).round() as u32);
        let key = format!("{}|{pw}x{ph}", path.display());
        if !self.imgs.contains_key(&key) {
            if !path.exists() { return None; }
            if self.imgs.len() > 200 { self.imgs.clear(); }
            // a failed decode is not remembered: one bad read must not blank the picture until restart
            let img = g.load_image(path, pw, ph)?;
            self.imgs.insert(key.clone(), Some(img));
        }
        self.imgs.get(&key)?.as_ref()
    }

    /// `pic` drawn into `r` with rounded corners. False when the file is missing or does not decode (nothing was drawn).
    pub fn picture(&mut self, p: &mut Pen, path: &std::path::Path, r: R, radius: f32) -> bool {
        let scale = p.c.scale;
        let g = p.c.g;
        let Some(img) = self.pic(g, scale, path, r.w, r.h) else { return false };
        p.c.clip_round(r, radius, |c| c.image(img, r, 1.0));
        true
    }

    /// `.grid`: auto-fill columns of at least 190 px, 10 px apart.
    pub fn grid(&mut self, p: &mut Pen, tiles: Vec<Tile>) {
        p.lead_gap(ROW_GAP);
        let cols = (((p.w + 10.0) / 200.0).floor() as usize).max(1);
        let tw = (p.w - 10.0 * (cols as f32 - 1.0)) / cols as f32;
        let th = (tw * 9.0 / 16.0).round() + 52.0;
        let rows = tiles.len().div_ceil(cols);
        let h = if rows == 0 { 0.0 } else { rows as f32 * th + (rows as f32 - 1.0) * 10.0 };
        if p.show(h) {
            for (i, t) in tiles.into_iter().enumerate() {
                let r = R::new(p.x + (i % cols) as f32 * (tw + 10.0), p.y + (i / cols) as f32 * (th + 10.0), tw, th);
                if r.y + r.h < p.lo || r.y > p.hi { continue; }
                if t.current { p.c.rect(R::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 25.0, p.col("primary")); }
                p.c.rect(r, 23.0, p.col("surfaceContainer"));
                let pv = R::new(r.x, r.y, r.w, th - 52.0);
                let (scale, g) = (p.c.scale, p.c.g);
                let img = t.img.as_ref().and_then(|i| self.pic(g, scale, i, pv.w, pv.h));
                p.c.clip_round(r, 23.0, |c| {
                    c.rect(pv, 0.0, p.cx.theme.c("surfaceContainerHigh"));
                    if let Some(img) = img { c.image(img, pv, 1.0); }
                });
                if !t.badge.is_empty() {
                    let bw = p.c.g.measure(&cap(&t.badge), txt(11.0, 400)).0.ceil() + 16.0;
                    let b = R::new(r.x + 8.0, r.y + 8.0, bw, 22.0);
                    p.c.rect(b, 11.0, alpha(ui::layer0(p.cx), 0.8));
                    p.c.text(&cap(&t.badge), b, txt(11.0, 400), p.col("onSurface"), Align::Center);
                }
                let m = R::new(r.x, r.y + th - 52.0, r.w, 52.0);
                p.c.text(&t.title, R::new(m.x + 10.0, m.y + 11.0, m.w - 10.0 - 36.0 - 6.0 - 10.0, 13.0 * LH), txt(13.0, 500), p.col("onSurface"), Align::Left);
                p.c.text(&t.sub, R::new(m.x + 10.0, m.y + 11.0 + 13.0 * LH, m.w - 62.0, 11.0 * LH), txt(11.0, 400), p.col("onSurfaceVariant"), Align::Left);
                let b = R::new(m.x + m.w - 10.0 - 36.0, m.y + 8.0, 36.0, 36.0);
                if t.busy { p.c.circle(b.x + 18.0, b.y + 18.0, 18.0, p.col("secondaryContainer")); p.spinner(b.x + 18.0, b.y + 18.0, 20.0); }
                else { let id = p.act(t.act); ui::icon_btn(p.c, p.cx, b, id, t.icon, IconKind::Tonal, 20.0, false); }
                if let Some(u) = t.link {
                    let id = p.act(Act::Do("url", u));
                    ui::icon_btn(p.c, p.cx, R::new(b.x - 36.0 - 4.0, b.y, 36.0, 36.0), id, "open_in_new", IconKind::Plain, 20.0, false);
                }
            }
        }
        p.y += h;
    }

    /// The four bar layout columns with draggable parts.
    fn bar_columns(&mut self, p: &mut Pen) {
        let lay = self.configured_bar_layout(&p.cx.cfg);
        let cw = (p.w - 24.0) / 4.0;
        let most = SIDES.iter().map(|s| lay.iter().filter(|m| m.1 == *s).count()).max().unwrap_or(0);
        let ch = (8.0 + 17.0 + most as f32 * 40.0 + 8.0).max(140.0);
        let Some(r) = p.row(ch) else { self.bl_geo.clear(); return };
        self.bl_geo.clear();
        let dragging = self.bl.as_ref().filter(|b| b.ghost).map(|b| b.id.clone());
        for (k, side) in SIDES.iter().enumerate() {
            let col = R::new(r.x + k as f32 * (cw + 8.0), r.y, cw, ch);
            let over = self.bl.as_ref().is_some_and(|b| b.ghost && b.target.as_ref().is_some_and(|t| t.0 == *side));
            if over { p.c.rect(col, 17.0, p.col("primary")); p.c.rect(R::new(col.x + 2.0, col.y + 2.0, col.w - 4.0, col.h - 4.0), 15.0, p.col("surfaceContainer")); }
            else { p.c.rect(col, 17.0, p.col("surfaceContainer")); }
            let title = ["Left", "Center", "Right", "Hidden"][k];
            p.c.text(title, R::new(col.x + 12.0, col.y + 8.0, col.w - 16.0, 15.0), txt(12.0, 500), p.col("onSurfaceVariant"), Align::Left);
            let mut items = vec![];
            let mut y = col.y + 8.0 + 17.0 + 6.0;
            for (id, _) in lay.iter().filter(|m| m.1 == *side) {
                let ir = R::new(col.x + 8.0, y, col.w - 16.0, 34.0);
                y += 40.0;
                items.push((id.clone(), ir));
                let (label, ic) = info(id);
                let ghosted = dragging.as_deref() == Some(id.as_str());
                let a = if ghosted { 0.35 } else { 1.0 };
                p.c.rect(ir, 12.0, alpha(p.col("surfaceContainerHigh"), a));
                if self.bl_focus.as_deref() == Some(id.as_str()) {
                    p.c.rect(ir, 12.0, p.col("primary"));
                    p.c.rect(R::new(ir.x + 2.0, ir.y + 2.0, ir.w - 4.0, ir.h - 4.0), 10.0, p.col("surfaceContainerHigh"));
                }
                if ir.y + ir.h > p.lo && ir.y < p.hi {
                    let aid = p.act(Act::Do("bl", id.clone()));
                    p.c.hit(ir, aid);
                }
                p.c.icon("drag_indicator", R::new(ir.x + 4.0, ir.y, 16.0, 34.0), ico(16.0, false), alpha(p.col("onSurfaceVariant"), a));
                p.c.icon(ic, R::new(ir.x + 26.0, ir.y, 18.0, 34.0), ico(18.0, false), alpha(p.col("onSurface"), a));
                p.c.text(label, R::new(ir.x + 50.0, ir.y, ir.w - 56.0, 34.0), txt(13.0, 400), alpha(p.col("onSurface"), a), Align::Left);
            }
            if over {
                if let Some((_, idx)) = self.bl.as_ref().and_then(|b| b.target.clone()) {
                    let rest: Vec<&R> = items.iter().filter(|(id, _)| dragging.as_deref() != Some(id.as_str())).map(|(_, r)| r).collect();
                    let ly = rest.get(idx).map_or_else(|| rest.last().map_or(col.y + 8.0 + 17.0 + 3.0, |l| l.y + 37.0), |n| n.y - 3.0);
                    p.c.rect(R::new(col.x + 12.0, ly, col.w - 24.0, 3.0), 1.5, p.col("primary"));
                }
            }
            self.bl_geo.push((side.to_string(), col, items));
        }
    }
}

impl<'p, 'a> Pen<'p, 'a> {
    /// `.lbl` caption inside a card (12 px muted).
    pub fn lead_label(&mut self, s: &str) {
        if let Some(r) = self.row(12.0 * LH) { self.c.text(s, r, txt(12.0, 400), self.col("onSurfaceVariant"), Align::Left); }
    }
    /// Adds spacing before something that isn't a card child (`dy`).
    pub fn lead_gap(&mut self, dy: f32) { self.y += dy; }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

const PREVIEW_W: f32 = 200.0;
const PREVIEW_H: f32 = 124.0;

/// The monitor's preview box: its shape scaled to fit the fixed preview area.
fn monitor_box(w: f32, h: f32) -> (f32, f32) {
    let k = (PREVIEW_W / w.max(1.0)).min(PREVIEW_H / h.max(1.0));
    ((w * k).round().max(8.0), (h * k).round().max(8.0))
}

/// Title and second line of a monitor's row: "DELL U2723QE", "Portrait, 1080 x 1920, its own picture".
/// An empty name falls back to "Display 2".
fn monitor_caption(name: &str, i: usize, w: i32, h: i32, custom: bool) -> (String, String) {
    let shape = if h > w { "Portrait" } else if w > h { "Landscape" } else { "Square" };
    (if name.is_empty() { format!("Display {}", i + 1) } else { name.to_string() }, format!("{shape}, {w} x {h}, {}", if custom { "its own picture" } else { "main wallpaper" }))
}

/// A local provider's install row: what is on disk, the download size and its Install, Update or Remove chip.
/// While this provider is the one installing, the row shows the download and a bar under it.
fn local_files_row(p: &mut Pen, id: &str, title: &str, installed_sub: &str, update: Option<String>) {
    let mb = crate::voice::download_bytes(id).map(|b| (b as f64 / 1_048_576.0).round() as u64).unwrap_or(0);
    let progress = crate::voice::download::progress();
    let busy = progress.running && progress.what == id;
    let installed = crate::voice::installed(id);
    let (sub, chip) = if busy { (progress.label(), None) }
        else if let (true, Some(u)) = (installed, update) { (u, Some(("download", "Update voices", Act::Do("voice-install", id.into())))) }
        else if installed { (installed_sub.to_string(), Some(("delete", "Remove", Act::Do("voice-remove", id.into())))) }
        else { (format!("Not installed. {mb} MB download"), Some(("download", "Install", Act::Do("voice-install", id.into())))) };
    match chip {
        Some((ic, label, act)) => {
            let w = chip_w(p.c, label, true) + 12.0;
            if let Some(r) = p.row_sub(44.0, "storage", &sub, w) {
                p.left(r, "storage", title, &sub, w);
                p.chip_right(r, Some(ic), label, act);
            }
        }
        None => {
            if let Some(r) = p.row_sub(44.0, "storage", &sub, 0.0) { p.left(r, "storage", title, &sub, 0.0); }
        }
    }
    if busy {
        if let Some(r) = p.row(8.0) {
            p.c.rect(R::new(r.x, r.y + 2.0, r.w, 4.0), 2.0, p.col("secondaryContainer"));
            p.c.rect(R::new(r.x, r.y + 2.0, r.w * progress.fraction(), 4.0), 2.0, p.col("primary"));
        }
    } else if progress.what == id && !progress.message.is_empty() {
        p.note(&progress.message, 12.0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_kept_fact_says_where_it_came_from() {
        use crate::agent::memory::{SOURCE_HEARD, SOURCE_SEEN};
        assert_eq!(super::source_label(Some(SOURCE_HEARD)), "Heard you say it");
        assert_eq!(super::source_label(Some(SOURCE_SEEN)), "A project you named");
        assert_eq!(super::source_label(None), "", "a fact the user asked to keep has no label");
    }

    #[test]
    fn a_failed_picture_decode_is_retried_not_cached() {
        use crate::gfx::Gfx;
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&crate::conf::pack_dir().join(r"assetsonts"), &std::env::temp_dir()).unwrap();
        let mut st = crate::settings::Settings::new((1100.0, 700.0));
        let f = std::env::temp_dir().join("zor-retry-probe.png");
        std::fs::write(&f, b"not a picture").unwrap();
        assert!(st.pic(&g, 1.0, &f, 8.0, 8.0).is_none());
        let ok = std::fs::read(crate::conf::pack_dir().join(r"images\greet-1793799724.webp"));
        if let Ok(b) = ok { std::fs::write(&f, b).unwrap(); assert!(st.pic(&g, 1.0, &f, 8.0, 8.0).is_some(), "second try decodes"); }
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn quick_repaints_wallpaper_replaced_at_the_same_path() {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        use std::{fs, time::Duration};

        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let dir = std::env::temp_dir().join(format!("zor-quick-preview-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wallpaper.jpg");
        let g = Gfx::new(&conf::pack_dir().join(r"assets\fonts"), &dir).unwrap();
        let cx = Ctx::new(true);
        let mut st = Settings::new((700.0, 480.0));
        let write_preview = |color, modified| {
            let mut image = tiny_skia::Pixmap::new(8, 8).unwrap();
            image.fill(color);
            fs::write(&path, crate::creator::encode_png(&image).unwrap()).unwrap();
            fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(modified).unwrap();
        };
        let mut paint_preview = || {
            let mut pixels = vec![0; 700 * 480 * 4];
            let mut canvas = Canvas::new(&g, &mut pixels, 700, 480, 1.0, 0).unwrap();
            let mut p = Pen::new(&mut canvas, &cx, 0.0, 0.0, 700.0, 0.0, 480.0);
            st.quick(&mut p, &path);
            let offset = (120 * 700 + 120) * 4;
            <[u8; 4]>::try_from(&pixels[offset..offset + 4]).unwrap()
        };

        let now = SystemTime::now();
        write_preview(tiny_skia::Color::from_rgba8(255, 0, 255, 255), now - Duration::from_secs(2));
        let before = paint_preview();
        write_preview(tiny_skia::Color::from_rgba8(0, 255, 0, 255), now);
        let after = paint_preview();
        fs::remove_file(path).unwrap();
        assert_eq!(before, [255, 0, 255, 255]);
        assert_eq!(after, [0, 255, 0, 255]);
    }

    use super::*;

    #[test]
    fn a_long_job_request_is_cut_to_one_line_that_fits() {
        let one_px = |t: &str| t.chars().count() as f32;
        assert_eq!(fit_line("short", 10.0, one_px), "short");
        let cut = fit_line("check my email and then my calendar", 12.0, one_px);
        assert_eq!(cut, "check my em…");
        assert!(one_px(&cut) <= 12.0);
        assert_eq!(fit_line("anything", 0.0, one_px), "…", "no room still returns a valid line");
    }

    /// Draws one sample job row `w` wide and returns the row and the rects of its two buttons.
    fn drawn_job_row(w: f32, paused: bool) -> (R, Vec<R>) {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let cx = Ctx::new(false);
        let job = crate::agent::jobs::Job { id: 1, schedule: "every day at 09:00".into(), request: "check my email".into(), conversation: "desktop".into(), next_run: 0, paused };
        let l = crate::agent::jobs::Listed { job, created: 1 };
        let row = {
            let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, w, 0.0, 800.0);
            job_row(&mut p, &l, 0).expect("the row is on screen")
        };
        let mut chips: Vec<R> = c.hits.iter().map(|(r, _)| *r).collect();
        chips.sort_by(|a, b| a.x.total_cmp(&b.x));
        (row, chips)
    }

    #[test]
    fn a_job_row_leaves_room_above_and_below_its_buttons() {
        // CLAUDE.md: 6 px above and below a chip in its row, 8 px between neighbours, at a roomy width and a narrow one
        for (w, paused) in [(600.0, false), (600.0, true), (360.0, false)] {
            let (row, chips) = drawn_job_row(w, paused);
            assert_eq!(chips.len(), 2, "Pause or Resume, and Cancel");
            for c in &chips {
                assert!(c.y - row.y >= 6.0, "{w}: {} px above a button", c.y - row.y);
                assert!(row.y + row.h - (c.y + c.h) >= 6.0, "{w}: {} px below a button", row.y + row.h - (c.y + c.h));
                assert!(c.x >= row.x && c.x + c.w <= row.x + row.w + 0.5, "{w}: a button leaves the row");
            }
            let (first, last) = (&chips[0], &chips[1]);
            assert!(last.x - (first.x + first.w) >= 8.0, "{w}: buttons are {} px apart", last.x - (first.x + first.w));
        }
    }

    fn model_list() -> Vec<(String, String)> {
        [("claude-cli:haiku", "Claude subscription: Haiku"), ("gemini-cli:default", "Gemini subscription"), ("codex-cli:default", "ChatGPT subscription"),
         ("gemini-2.5-flash", "Gemini 2.5 Flash"), ("gpt-4o-mini", "GPT-4o mini")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn contacts_are_listed_under_their_own_app() {
        assert_eq!(contact_app_label("whatsapp"), ("chat", "WhatsApp"));
        assert_eq!(contact_app_label("discord"), ("forum", "Discord"));
        for a in ["whatsappweb", "whatsapp-web", "whatsapp web"] { assert_eq!(contact_app_label(a), ("language", "WhatsApp Web"), "{a}"); }
        assert_eq!(contact_app_label("signal"), ("chat", "WhatsApp"), "an unknown app keeps the old label");
    }

    #[test]
    fn the_screen_model_picker_offers_only_models_that_can_read_images() {
        let ids = |v: &[(Value, String)]| v.iter().map(|(i, _)| i.as_str().unwrap().to_string()).collect::<Vec<_>>();
        let v = screen_model_choices(&model_list(), "");
        assert_eq!(ids(&v), ["", "claude-cli:haiku", "gemini-2.5-flash", "gpt-4o-mini"], "the sidebar's model first, text-only ones dropped, order kept");
        assert_eq!(v[0].1, "Same as the sidebar's AI model");
        assert_eq!(v[1].1, "Claude subscription: Haiku", "names come through");
    }

    #[test]
    fn a_text_only_model_that_is_already_chosen_stays_so_the_picker_is_never_blank() {
        let v = screen_model_choices(&model_list(), "gemini-cli:default");
        assert!(v.iter().any(|(i, _)| i == "gemini-cli:default"), "kept, so the user can see and change it");
        assert!(!v.iter().any(|(i, _)| i == "codex-cli:default"), "the other text-only one is still hidden");
    }

    #[test]
    fn the_screen_model_picker_works_before_the_list_has_loaded() {
        let v = screen_model_choices(&[], "");
        assert_eq!(v.len(), 1, "just the sidebar's model while the list loads");
        assert_eq!(screen_model_choices(&[], "claude-cli:sonnet").len(), 1, "a chosen model that isn't listed yet is not invented");
    }

    #[test]
    fn monitor_captions() {
        assert_eq!(monitor_caption("DELL U2723QE", 1, 1080, 1920, true), ("DELL U2723QE".into(), "Portrait, 1080 x 1920, its own picture".into()));
        assert_eq!(monitor_caption("", 1, 2560, 1440, false), ("Display 2".into(), "Landscape, 2560 x 1440, main wallpaper".into()));
        assert_eq!(monitor_caption("x", 0, 800, 800, false).1, "Square, 800 x 800, main wallpaper");
    }

    #[test]
    fn monitor_boxes_keep_their_shape_inside_the_preview_area() {
        assert_eq!(monitor_box(1920.0, 1080.0), (200.0, 113.0));
        assert_eq!(monitor_box(1080.0, 1920.0), (70.0, 124.0));
        for (w, h) in [(3440.0, 1440.0), (800.0, 800.0), (0.0, 0.0)] { let (bw, bh) = monitor_box(w, h); assert!(bw <= PREVIEW_W && bh <= PREVIEW_H && bw >= 8.0 && bh >= 8.0, "{w}x{h}"); }
    }

    #[test]
    fn captions() {
        assert_eq!(cap("all"), "All");
        assert_eq!(cap("video"), "Video");
        assert_eq!(cap(""), "");
    }

    #[test]
    fn every_page_has_its_id() {
        assert_eq!(registry::PAGES.iter().map(|p| p.key).collect::<Vec<_>>(), ["quick", "wallpapers", "presets", "bar", "coastal", "widgets", "island", "sidebar", "keys", "buddies", "contacts", "commands", "creator", "voice", "services", "usage", "about"]);
        assert!(crate::settings::layout::BAR_MODULES.iter().all(|m| !m.2.is_empty()));
        assert_eq!(LANGS.len(), 49);
    }

    #[test]
    fn card_size_choices_are_real_grids() {
        for (v, _) in CARD_SIZES { assert!(v.is_empty() || crate::desk::grid_size(v).is_some(), "{v}"); }
        for id in crate::desk::SIZED { assert!(DESKTOP_WIDGETS.iter().any(|w| w.0 == id), "{id}"); }
    }
}

/// Height of a box of three poses whose pictures are at most `max_h` tall: room for them above the feet, the title above
/// that and the labels below.
fn stances_h(max_h: f32) -> f32 { max_h + 50.0 }

/// A box with a buddy standing, walking and sitting, drawn by the bar's own code (`buddy::draw_preview`); `what` is how he looks
/// and where his pictures are kept, or None to show `empty` in the box instead.
fn stances_box(p: &mut Pen, title: &str, what: Option<(&crate::buddy::Appearance, &mut crate::buddy::Sprites)>, empty: &str, max_h: f32) {
    let h = stances_h(max_h);
    let Some(r) = p.row(h + 12.0) else { return };
    let b = R::new(r.x + 12.0, r.y + 6.0, r.w - 24.0, h);
    p.c.rect(b, 12.0, p.col("surfaceContainer"));
    p.c.text(title, R::new(b.x + 10.0, b.y + 6.0, b.w - 120.0, 14.0), txt(11.0, 500), p.col("onSurfaceVariant"), Align::Left);
    let Some((ap, sprites)) = what else {
        p.c.text(empty, R::new(b.x + 10.0, b.y + 24.0, b.w - 20.0, h - 30.0), txt(13.0, 400), p.col("onSurfaceVariant"), Align::Center);
        return;
    };
    let feet = b.y + h - 30.0;
    for (i, (stance, label)) in [("stand", "Standing"), ("walk", "Walking"), ("sit", "Sitting")].into_iter().enumerate() {
        let x = b.x + b.w * (i as f32 * 2.0 + 1.0) / 6.0;
        crate::buddy::draw_preview(p.c, ap, sprites, x, feet, stance, p.t, max_h);
        p.c.text(label, R::new(x - 40.0, b.y + h - 17.0, 80.0, 14.0), txt(11.0, 400), p.col("onSurfaceVariant"), Align::Center);
        if i == 0 && feet - max_h - 18.0 >= b.y + 16.0 {
            let bubble = R::new(x - 36.0, feet - max_h - 18.0, 72.0, 16.0);
            p.c.rect(bubble, 6.0, p.col("secondaryContainer"));
            p.c.text("Ready!", bubble, txt(10.0, 500), p.col("onSecondaryContainer"), Align::Center);
        }
    }
}

/// What the buddy preview calls a buddy: the name typed for the slot, else the character's own.
fn buddy_label<'a>(name: &'a str, character: &'a str) -> &'a str { let n = name.trim(); if n.is_empty() { character } else { n } }

#[cfg(test)]
mod page_header_tests {
    use super::*;

    /// Height of the creator page laid out with this config.
    fn creator_height(cfg: &str) -> f32 {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = conf::Config::parse(cfg);
        let mut st = Settings::new((800.0, 800.0)).on_page("creator");
        let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, 600.0, 0.0, 0.0);
        p.dry = true;
        st.creator_page(&mut p);
        p.y
    }

    #[test]
    fn long_pages_list_their_sections_for_the_jump_chips() {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join(r"assetsonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let cx = Ctx::new(false);
        let mut st = Settings::new((800.0, 800.0)).on_page("widgets");
        let names = st.section_names(&mut c, &cx, 600.0);
        assert!(shows_jump(names.len()), "the Widgets page has many sections: {names:?}");
        assert!(names.iter().any(|n| n == "Widgets"), "{names:?}");
        assert!(!shows_jump(1) && shows_jump(2));
        st.sections = names;
        st.section_tabs.insert(st.page, "Widgets".into());
        let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, 600.0, 0.0, 800.0);
        p.dry = true;
        st.page(&mut p);
        assert_eq!(p.heads.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(), vec!["Widgets"]);
        assert!(!p.tags.is_empty());
        assert!(p.tags.iter().all(|t| t.0 == "Widgets"));
        let selected_height = p.y;
        st.section_tabs.insert(st.page, "Pomodoro".into());
        let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, 600.0, 0.0, 800.0);
        p.dry = true;
        st.page(&mut p);
        assert_eq!(p.heads.iter().map(|h| h.0.as_str()).collect::<Vec<_>>(), vec!["Pomodoro"]);
        assert!(p.tags.iter().all(|t| t.0 == "Pomodoro"));
        assert!(p.y < selected_height, "hidden sections must not occupy space");
    }

    #[test]
    fn widget_settings_live_only_on_the_widgets_page() {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join("assets").join("fonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let mut cx = Ctx::new(false);
        let mut sections = |style: &str, page: &str| {
            cx.cfg = conf::Config::parse(&format!(r#"{{"desktop":{{"coastalOptions":{{"widgetStyle":"{style}"}}}}}}"#));
            let mut st = Settings::new((800.0, 800.0)).on_page(page);
            st.sync(&cx);
            st.section_names(&mut c, &cx, 600.0)
        };
        let shared = ["Widgets", "Appearance", "Content", "Image cards", "Greeting card", "Pomodoro"];
        assert_eq!(sections("coastal", "widgets"), shared, "macOS tiles have their own sizes");
        assert_eq!(sections("standard", "widgets"), ["Widgets", "Appearance", "Content", "Card sizes", "Image cards", "Greeting card", "Pomodoro"]);
        for page in ["bar", "coastal"] {
            let names = sections("coastal", page);
            assert!(!names.is_empty() && !names.iter().any(|n| shared.contains(&n.as_str())), "{page}: {names:?}");
        }
    }

    #[test]
    fn the_creator_page_lays_out_the_same_with_or_without_a_picture() {
        let empty = creator_height("{}");
        assert!(empty > 600.0, "preview and five sections: {empty}");
        assert_eq!(creator_height(r#"{"buddies":{"make":{"image":"buddy-make-1.png"}}}"#), empty, "a picture changes what the preview shows, not how tall it is");
        // the default height, 64, is already taller than a top bar allows, so it carries the note about that
        assert_eq!(creator_height(r#"{"buddies":{"make":{"height":120}}}"#), empty, "a tall buddy has the top-bar note too");
        assert!(creator_height(r#"{"buddies":{"make":{"height":54}}}"#) < empty, "one that fits a top bar needs no note");
    }

    #[test]
    fn the_monitor_card_is_measured_with_its_brightness_sliders() {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let cx = Ctx::new(false);
        let mut st = Settings::new((800.0, 800.0));
        let mon = |i: u32, n: &str| json!({ "i": i, "w": 1920, "h": 1080, "name": n, "file": "" });
        st.wmons = Load::Ready(vec![mon(0, "A"), mon(1, "B")]);
        st.mons = Load::Ready(vec!["0|A".into(), "1|B".into()]);
        let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, 600.0, 0.0, 0.0);
        p.dry = true; // nothing is on screen in the measuring pass, yet the sliders still take their room
        assert!(st.monitor_wallpapers(&mut p));
        assert!(p.measured[0] >= 2.0 * (PREVIEW_H + 24.0 + 40.0), "two pictures and two sliders: {}", p.measured[0]);
    }

    #[test]
    fn the_boxes_leave_room_for_the_tallest_picture() {
        assert!(stances_h(64.0) >= 64.0 + 30.0 + 14.0 + 6.0, "feet 30 above the bottom for the sitting legs and labels, title above the head");
        assert!(stances_h(100.0) > stances_h(64.0));
    }

    #[test]
    fn the_preview_names_the_buddy_by_its_own_name_else_the_characters() {
        assert_eq!(buddy_label("  Kuro ", "Gojo"), "Kuro");
        assert_eq!((buddy_label("   ", "Gojo"), buddy_label("", "Gojo")), ("Gojo", "Gojo"));
    }

    fn buddies_height(saved: bool) -> f32 {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join(r"assetsonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let mut cx = Ctx::new(false);
        if saved { cx.cfg = conf::Config::parse(r#"{"buddies": {"customEnabled": true, "a": {"character": "c1"}, "custom": [{"id": "c1", "name": "X"}]}}"#); }
        let mut st = Settings::new((800.0, 800.0)).on_page("buddies");
        let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, 600.0, 0.0, 0.0);
        p.dry = true;
        st.buddies(&mut p);
        p.y
    }

    #[test]
    fn saved_buddy_row_only_takes_space_when_shown() {
        assert!(buddies_height(true) > buddies_height(false) + 30.0);
    }

    /// Height of the Contacts page (`page`) or of the Buddies page, laid out with these contacts and, if given, the entry being edited.
    fn contacts_height(list: &[&str], editing: &str, page: bool) -> f32 {
        use crate::{app::Ctx, gfx::{Canvas, Gfx}};
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let g = Gfx::new(&conf::pack_dir().join(r"assets\fonts"), &std::env::temp_dir()).unwrap();
        let mut px = vec![0u8; 800 * 800 * 4];
        let mut c = Canvas::new(&g, &mut px, 800, 800, 1.0, 0).unwrap();
        let mut cx = Ctx::new(false);
        cx.cfg = conf::Config::parse(&json!({ "buddies": { "contacts": list } }).to_string());
        let mut st = Settings::new((800.0, 800.0)).on_page(if page { "contacts" } else { "buddies" });
        if !editing.is_empty() { st.fields.entry("contact-edit".into()).or_insert_with(|| crate::settings::Field::new(false)).tb.set(editing); }
        let mut p = Pen::new(&mut c, &cx, 0.0, 0.0, 600.0, 0.0, 0.0);
        p.dry = true;
        if page { st.contacts_page(&mut p) } else { st.buddies(&mut p) }
        p.y
    }

    #[test]
    fn the_contacts_are_no_longer_on_the_buddies_page() {
        let three = ["A=whatsapp:1", "B=discord:2", "C=whatsapp:3"];
        assert_eq!(contacts_height(&[], "", false), contacts_height(&three, "", false), "the list and its form moved out of Voice commands");
    }

    #[test]
    fn the_contacts_page_grows_with_the_list_and_while_one_is_being_edited() {
        let two = ["A=whatsapp:1", "B=discord:2"];
        assert!(contacts_height(&two, "", true) > contacts_height(&[], "", true), "a row per contact");
        assert!(contacts_height(&two, "A=whatsapp:1", true) > contacts_height(&two, "", true) + 30.0, "an 'Editing A' row with a Cancel button appears");
    }

    #[test]
    fn the_speech_dropdown_line_shows_size_and_whether_a_download_is_needed() {
        assert_eq!(speech_option_label("Parakeet TDT v3", 670, true), "Parakeet TDT v3 · 670 MB");
        assert_eq!(speech_option_label("Parakeet TDT v2", 661, false), "Parakeet TDT v2 · 661 MB · download");
    }

    #[test]
    fn every_page_has_a_blurb() {
        for d in registry::PAGES.iter() { assert!(!d.blurb.is_empty(), "{}", d.key); }
        assert_ne!(registry::def_of(registry::Page::Quick).blurb, registry::def_of(registry::Page::About).blurb);
        assert_ne!(registry::def_of(registry::Page::Contacts).blurb, registry::def_of(registry::Page::Buddies).blurb, "the new page has its own line");
    }

    #[test]
    fn every_page_maps_to_a_valid_category() {
        for (idx, d) in registry::PAGES.iter().enumerate() {
            let cat = category_of_page(idx);
            assert!(["Personalization", "Interface", "Buddies & Voice", "System"].contains(&cat), "page {} has valid category {cat}", d.key);
        }
        assert_eq!(category_of_page(0), "Personalization");
        assert_eq!(category_of_page(registry::index_of(registry::Page::Sidebar)), "Interface");
        assert_eq!(category_of_page(registry::index_of(registry::Page::Buddies)), "Buddies & Voice");
        assert_eq!(category_of_page(registry::index_of(registry::Page::About)), "System");
    }

    #[test]
    fn key_conflict_detector_identifies_duplicate_combos() {
        let clean_cfg = conf::Config::parse("{}");
        let conflicts = detect_key_conflicts(&clean_cfg);
        // Default config has unique keybinds
        assert!(conflicts.is_empty(), "default keybindings should have no collisions");

        // When a user sets duplicate keybinds on two different actions
        let duplicate_cfg = conf::Config::parse(r#"{"keybinds": {"terminal": ["Alt+Enter"], "files": ["Alt+Enter"]}}"#);
        let conflicts = detect_key_conflicts(&duplicate_cfg);
        assert_eq!(conflicts.len(), 1, "should detect 1 duplicate combination");
        assert!(conflicts.contains_key("alt+enter"));
        let actions = &conflicts["alt+enter"];
        assert!(actions.contains(&"Terminal"));
        assert!(actions.contains(&"File Explorer"));
    }
}
