use crate::{
    artwork, credentials,
    downloads::{
        steamgrid::{self, Choice, Client, Picture},
        Kind,
    },
    island::Island,
    render::{rect, rgb, Bitmap, Canvas, Rect},
};
use std::{path::PathBuf, rc::Rc, sync::mpsc, thread, time::Instant};

const ROLES: [(Kind, &str); 4] = [
    (Kind::Cover, "Cover"),
    (Kind::Hero, "Background"),
    (Kind::Logo, "Logo"),
    (Kind::Icon, "Icon"),
];
const PAGE: usize = 6;
type Task = Box<dyn FnOnce() + Send>;
type Pixels = (u32, u32, Vec<u8>);
enum Event {
    Status(&'static str),
    Key(&'static str),
    Games(Vec<Choice>),
    Rows(Vec<Picture>),
    Thumb(usize, Option<Pixels>),
    Apply(Vec<u8>),
    Error(&'static str),
}
pub enum Action {
    Key(&'static str),
    Apply(usize, Kind, Vec<u8>),
}
#[derive(Default)]
pub struct Gallery {
    island: Island,
    open: bool,
    game: Option<usize>,
    linked: [bool; 4],
    field: String,
    replace: bool,
    role: usize,
    games: Vec<Choice>,
    target: Option<Choice>,
    originals: Vec<Picture>,
    style: Option<String>,
    size: Option<String>,
    pictures: Vec<Picture>,
    thumbs: [Option<Rc<Bitmap>>; PAGE],
    failed: [bool; PAGE],
    page: usize,
    selected: Option<usize>,
    pending: Option<mpsc::Receiver<Event>>,
    worker: Option<mpsc::Sender<Task>>,
    busy: bool,
    saving: bool,
    deleting: bool,
    status: String,
    pub pointer: Option<(f32, f32)>,
    cache: PathBuf,
    wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl Gallery {
    pub fn blocks(&self) -> bool {
        self.open || self.moving()
    }
    pub fn moving(&self) -> bool {
        self.island.active()
    }
    pub fn tick(&mut self, motion: bool, now: Instant) {
        self.island.sync(self.open, motion, now);
        self.island.tick(now);
        if !self.blocks() && self.wake.is_some() {
            *self = Self::default();
        }
    }
    pub fn begin(
        &mut self,
        cache: PathBuf,
        game: Option<(usize, String, [bool; 4])>,
        wake: impl Fn() + Send + Sync + 'static,
    ) {
        *self = Self {
            open: true,
            cache,
            wake: Some(std::sync::Arc::new(wake)),
            replace: true,
            ..Default::default()
        };
        if let Some((id, title, linked)) = game {
            self.game = Some(id);
            self.field = title;
            self.linked = linked;
            self.search();
        } else {
            self.run(false, |_| Ok(Event::Status(credentials::status()?)));
        }
    }
    fn run(
        &mut self,
        busy: bool,
        job: impl FnOnce(&dyn Fn(Event) -> bool) -> steamgrid::Result<Event> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        // Replacing the receiver invalidates all late replies, including an in-flight Apply.
        self.pending = Some(rx);
        self.busy = busy;
        let wake = self.wake.clone().unwrap();
        let worker = self.worker.get_or_insert_with(|| {
            let (sender, queue) = mpsc::channel::<Task>();
            thread::spawn(move || {
                while let Ok(task) = queue.recv() {
                    // Coalesce rapid tab, filter and wheel changes while a request is running.
                    let latest = queue.try_iter().last().unwrap_or(task);
                    latest();
                }
            });
            sender
        });
        let _ = worker.send(Box::new(move || {
            let post = |event| {
                if tx.send(event).is_err() {
                    return false;
                }
                wake();
                true
            };
            post(job(&post).unwrap_or_else(Event::Error));
        }));
    }
    pub fn drain(&mut self) -> Option<Action> {
        while let Some(event) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match event {
                Event::Thumb(i, pixels) => {
                    self.failed[i] = pixels.is_none();
                    self.thumbs[i] = pixels.map(|(w, h, bytes)| Bitmap::new(w, h, bytes));
                    continue;
                }
                Event::Rows(rows) => {
                    self.originals = rows.clone();
                    self.pictures = rows;
                    self.preview();
                    continue;
                }
                Event::Games(games) => {
                    self.games = games;
                    let name = super::downloads::normalized(&self.field);
                    let mut matches = self
                        .games
                        .iter()
                        .filter(|g| super::downloads::normalized(&g.name) == name);
                    if let Some(g) = matches.next().cloned().filter(|_| matches.next().is_none()) {
                        self.target = Some(g);
                        self.load_role();
                        continue;
                    }
                    self.status = "Choose a matching game".into();
                }
                Event::Apply(bytes) => {
                    let id = self.game?;
                    self.close();
                    return Some(Action::Apply(id, ROLES[self.role].0, bytes));
                }
                Event::Key(msg) => {
                    self.saving = false;
                    self.close();
                    return Some(Action::Key(msg));
                }
                Event::Status(msg) | Event::Error(msg) => self.status = msg.into(),
            }
            self.busy = false;
            self.saving = false;
            self.pending = None;
        }
        None
    }
    pub fn close(&mut self) {
        if self.saving {
            return;
        }
        self.open = false;
        self.pending = None;
        self.worker = None;
        if self.game.is_none() {
            self.field.clear();
        }
    }
    fn search(&mut self) {
        let term = self.field.trim().to_owned();
        if term.is_empty() {
            self.status = "Enter a game title.".into();
            return;
        }
        self.games.clear();
        self.target = None;
        self.reset();
        self.status = "Searching SteamGridDB…".into();
        let cache = self.cache.clone();
        self.run(true, move |_| {
            Ok(Event::Games(Client::new(&cache, false)?.search(&term)?))
        });
    }
    fn reset(&mut self) {
        self.page = 0;
        self.selected = None;
        self.originals.clear();
        self.style = None;
        self.size = None;
        self.pictures.clear();
        self.thumbs = Default::default();
        self.failed = [false; PAGE];
    }
    fn load_role(&mut self) {
        self.reset();
        let Some(game) = self.target.clone() else {
            return;
        };
        let cache = self.cache.clone();
        let role = ROLES[self.role].0;
        self.status = "Finding artwork…".into();
        self.run(true, move |_| {
            Ok(Event::Rows(
                Client::new(&cache, false)?.images(&format!("game/{}", game.id), role)?,
            ))
        });
    }
    // Cycle through only the styles and dimensions present in this response.
    fn filter(&mut self, style: bool) {
        let values: std::collections::BTreeSet<_> = self
            .originals
            .iter()
            .filter(|pic| style || self.style.as_ref().is_none_or(|s| s == &pic.style))
            .map(|pic| if style { &pic.style } else { &pic.size })
            .collect();
        if style {
            self.size = None;
        }
        let field = if style {
            &mut self.style
        } else {
            &mut self.size
        };
        *field = values
            .into_iter()
            .find(|v| field.as_ref().is_none_or(|s| *v > s))
            .cloned();
        self.pictures = self
            .originals
            .iter()
            .filter(|p| {
                self.style.as_ref().is_none_or(|s| s == &p.style)
                    && self.size.as_ref().is_none_or(|s| s == &p.size)
            })
            .cloned()
            .collect();
        self.page = 0;
        self.preview();
    }
    fn preview(&mut self) {
        self.selected = None;
        self.thumbs = Default::default();
        self.failed = [false; PAGE];
        let urls: Vec<_> = self
            .pictures
            .iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .map(|p| p.thumb.clone())
            .collect();
        self.status = "Loading previews…".into();
        self.run(false, move |post| {
            let mut ok = false;
            for (i, url) in urls.iter().enumerate() {
                let pixels = steamgrid::download(url, true)
                    .ok()
                    .and_then(|b| artwork::decode_bytes(&b, 320));
                ok |= pixels.is_some();
                if !post(Event::Thumb(i, pixels)) {
                    break;
                }
            }
            Ok(Event::Status(if ok {
                "Choose an image, then click Apply."
            } else {
                "Previews unavailable. Try another page."
            }))
        });
    }
    fn count(&self) -> usize {
        if self.target.is_some() {
            self.pictures.len()
        } else {
            self.games.len()
        }
    }
    pub fn turn(&mut self, next: bool) {
        if self.busy || !self.open {
            return;
        }
        if next && (self.page + 1) * PAGE < self.count() {
            self.page += 1;
        } else if !next && self.page > 0 {
            self.page -= 1;
        } else {
            return;
        }
        if self.target.is_some() {
            self.preview();
        }
    }
    pub fn character(&mut self, ch: u16) {
        if !self.open || self.saving {
            return;
        }
        if ch == 1 {
            self.replace = true;
            return;
        }
        let input = match ch {
            22 => {
                let Some(text) = credentials::paste() else {
                    return;
                };
                text.trim().to_owned()
            }
            8 => String::new(),
            0..=31 | 127 => return,
            _ => {
                let Some(c) = char::from_u32(ch as u32) else {
                    return;
                };
                c.to_string()
            }
        };
        if self.game.is_none() && !input.bytes().all(|b| b.is_ascii_graphic()) {
            return;
        }
        if self.replace {
            self.field.clear();
        } else if ch == 8 {
            self.field.pop();
        }
        self.replace = false;
        self.deleting = false;
        let max: usize = if self.game.is_some() { 96 } else { 128 };
        self.field.extend(
            input
                .chars()
                .filter(|c| !c.is_control())
                .take(max.saturating_sub(self.field.chars().count())),
        );
        if self.game.is_some() {
            self.pending = None;
            self.busy = false;
            self.target = None;
            self.games.clear();
            self.reset();
            self.status = "Press Enter to search.".into();
        }
    }
    pub fn submit(&mut self) {
        if !self.open || self.saving {
            return;
        }
        if self.game.is_some() {
            if self.busy {
                return;
            }
            self.search();
            return;
        }
        if !credentials::valid(&self.field) {
            self.status = "Enter a valid API key.".into();
            return;
        }
        self.deleting = false;
        let token = std::mem::take(&mut self.field);
        self.status = "Verifying API key…".into();
        self.saving = true;
        self.run(true, move |_| {
            steamgrid::verify(&token)?;
            credentials::save(Some(&token))?;
            Ok(Event::Key("SteamGridDB key saved"))
        });
    }
    pub fn click(&mut self, w: f32, h: f32, x: f32, y: f32) {
        if !self.open || self.moving() || self.saving {
            return;
        }
        let l = Layout::new(w, h, self.game.is_none());
        let hit = |r: Rect| r.contains(x, y);
        if hit(l.cancel) {
            self.close();
            return;
        }
        if hit(l.field) {
            self.replace = true;
            return;
        }
        if self.game.is_none() {
            if hit(l.apply) {
                self.submit();
            } else if hit(l.prev) {
                if !self.deleting {
                    self.deleting = true;
                    self.status = "Click Remove again to delete the saved key.".into();
                    return;
                }
                self.saving = true;
                self.run(true, |_| {
                    credentials::save(None)?;
                    Ok(Event::Key("Saved SteamGridDB key removed"))
                });
            }
            return;
        }
        if hit(l.search) {
            self.submit();
            return;
        }
        if hit(l.prev) {
            self.turn(false);
            return;
        }
        if hit(l.next) {
            self.turn(true);
            return;
        }
        if hit(l.back) && self.target.is_some() {
            self.target = None;
            self.reset();
            self.pending = None;
            self.busy = false;
            self.status = "Choose a matching game".into();
            return;
        }
        for i in 0..4 {
            if hit(l.tab(i)) && self.role != i {
                self.role = i;
                if self.target.is_some() {
                    self.load_role();
                }
                return;
            }
        }
        if self.busy {
            return;
        }
        if !self.originals.is_empty() {
            for i in 0..2 {
                if hit(l.filter(i)) {
                    self.filter(i == 0);
                    return;
                }
            }
        }
        if hit(l.apply) {
            if let Some(pic) = self.selected.and_then(|i| self.pictures.get(i)) {
                let url = pic.url.clone();
                self.status = "Downloading original…".into();
                self.run(true, move |_| {
                    Ok(Event::Apply(steamgrid::download(&url, false)?))
                });
            }
            return;
        }
        for i in 0..PAGE {
            if !hit(l.tile(i)) {
                continue;
            }
            let index = self.page * PAGE + i;
            if self.target.is_none() {
                if let Some(g) = self.games.get(index) {
                    self.target = Some(g.clone());
                    self.load_role();
                }
            } else if self.thumbs[i].is_some() {
                self.selected = Some(index);
            }
            break;
        }
    }
}

struct Layout {
    area: Rect,
    field: Rect,
    search: Rect,
    cancel: Rect,
    apply: Rect,
    back: Rect,
    prev: Rect,
    next: Rect,
}
impl Layout {
    fn new(w: f32, h: f32, key: bool) -> Self {
        let width = (w - 36.).min(if key { 550. } else { 840. });
        let height = (h - 28.).min(if key { 246. } else { 550. });
        let area = rect((w - width) / 2., (h - height) / 2., width, height);
        let field = rect(
            area.x + 22.,
            area.y + 59.,
            width - if key { 44. } else { 154. },
            38.,
        );
        let search = rect(field.right() + 10., field.y, 100., 38.);
        let apply = rect(area.right() - 158., area.bottom() - 57., 136., 36.);
        let cancel = rect(apply.x - 102., apply.y, 92., 36.);
        let prev = rect(field.x, apply.y, if key { 110. } else { 40. }, 36.);
        let next = prev.offset(48., 0.);
        let back = rect(area.right() - 154., area.y + 14., 132., 34.);
        Self {
            area,
            field,
            search,
            cancel,
            apply,
            prev,
            next,
            back,
        }
    }
    fn filter(&self, i: usize) -> Rect {
        let x = self.next.right() + 60.;
        let w = ((self.cancel.x - x - 8.) / 2.).min(142.);
        rect(x + w * i as f32, self.cancel.y, w - 5., self.cancel.h)
    }
    fn tab(&self, i: usize) -> Rect {
        let width = (self.area.w - 44.) / 4.;
        rect(
            self.field.x + width * i as f32,
            self.field.bottom() + 10.,
            width - 4.,
            31.,
        )
    }
    fn tile(&self, i: usize) -> Rect {
        let width = (self.area.w - 34.) / 3.;
        let height = (self.area.h - 237.) / 2.;
        rect(
            self.field.x + width * (i % 3) as f32,
            self.area.y + 173. + height * (i / 3) as f32,
            width - 10.,
            height - 9.,
        )
    }
}

impl Gallery {
    pub fn paint(&self, p: &Canvas, w: f32, h: f32, settings: Rect, more: Rect) {
        let key = self.game.is_none();
        let l = Layout::new(w, h, key);
        let Some(panel) = self.island.morph(if key { settings } else { more }, l.area) else {
            return;
        };
        let text = rgb(0xf8f6ff);
        let muted = rgb(0xbab6cf);
        let accent = rgb(0xe8deff);
        let dark = rgb(0x161722);
        p.fill(p.area(), 0., rgb(0x060813).alpha(0.68 * panel.opacity));
        p.fill(panel.bounds, panel.radius + 7., dark);
        p.stroke(panel.bounds, panel.radius + 7., 1., text.alpha(0.17));
        p.clip(panel.bounds);
        p.layer(panel.rows, (1. - panel.rows) * 8., || {
            let hover = |r: Rect| self.pointer.is_some_and(|(x, y)| r.contains(x, y));
            let button = |r: Rect, label: &str, primary: bool, enabled: bool| {
                let alpha = if enabled { 1. } else { 0.36 };
                p.fill(
                    r,
                    r.h / 2.,
                    if primary {
                        accent.alpha(alpha)
                    } else {
                        text.alpha(if hover(r) && enabled { 0.15 } else { 0.06 })
                    },
                );
                p.text(
                    label,
                    r,
                    14.,
                    600,
                    if primary { dark } else { text.alpha(alpha) },
                    true,
                );
            };
            p.text(
                if key {
                    "SteamGridDB API key"
                } else {
                    "SteamGridDB artwork"
                },
                rect(l.field.x, l.area.y + 11., l.area.w - 185., 40.),
                22.,
                720,
                text,
                false,
            );
            p.fill(l.field, 15., text.alpha(0.07));
            p.stroke(l.field, 15., 1., accent.alpha(0.46));
            let shown = if self.field.is_empty() {
                if key {
                    "Paste API key with Ctrl+V"
                } else {
                    "Search by game title"
                }
                .to_owned()
            } else if key {
                "•".repeat(self.field.len().min(42))
            } else {
                self.field.clone()
            };
            let line = l.field.inset(13., 0.);
            if self.replace && !self.field.is_empty() {
                p.fill(
                    rect(
                        line.x,
                        line.y + 7.,
                        p.measure(&shown, 15., 500).min(line.w),
                        line.h - 14.,
                    ),
                    4.,
                    accent.alpha(0.22),
                );
            }
            p.text(
                &shown,
                line,
                15.,
                500,
                if self.field.is_empty() { muted } else { text },
                false,
            );
            button(l.cancel, "Cancel", false, !self.saving);
            if key {
                p.text(
                    &self.status,
                    rect(l.field.x, l.field.bottom() + 8., l.field.w, 29.),
                    14.,
                    550,
                    accent,
                    false,
                );
                p.text(
                    "steamgriddb.com/profile/preferences/api",
                    rect(l.field.x, l.field.bottom() + 38., l.field.w, 26.),
                    14.,
                    450,
                    muted,
                    false,
                );
                button(
                    l.prev,
                    if self.deleting { "Confirm" } else { "Remove" },
                    false,
                    !self.saving,
                );
                button(
                    l.apply,
                    "Verify & save",
                    true,
                    !self.saving && !self.field.is_empty(),
                );
                return;
            }
            if self.target.is_some() {
                button(l.back, "All matches", false, true);
            }
            button(l.search, "Search", false, !self.busy);
            for (i, (_, name)) in ROLES.iter().enumerate() {
                button(l.tab(i), name, self.role == i, true);
            }
            let info =
                if !self.busy && self.selected.is_some() && !self.status.starts_with("Cannot") {
                    if self.linked[self.role] {
                        "Apply will replace this linked image only. The original file stays intact."
                    } else {
                        if self.role == 3 {
                            "Icon is used when no cover or background is available."
                        } else {
                            "Apply to this game only."
                        }
                    }
                } else {
                    &self.status
                };
            let title = self
                .target
                .as_ref()
                .map(|g| format!("{}   ·   {info}", g.name))
                .unwrap_or_else(|| info.into());
            p.text(
                &title,
                rect(l.field.x, l.area.y + 139., l.area.w - 44., 30.),
                13.,
                500,
                muted,
                false,
            );
            for i in 0..PAGE {
                let r = l.tile(i);
                let idx = self.page * PAGE + i;
                if idx >= self.count() {
                    break;
                }
                p.fill(r, 12., text.alpha(if hover(r) { 0.14 } else { 0.055 }));
                if self.target.is_none() {
                    let g = &self.games[idx];
                    p.text(
                        &g.name,
                        r.inset(8., 2.).offset(0., -10.),
                        15.,
                        650,
                        text,
                        true,
                    );
                    p.text(
                        &format!("ID {}", g.id),
                        r.offset(0., 14.),
                        12.,
                        500,
                        muted,
                        true,
                    );
                } else if let Some(b) = &self.thumbs[i] {
                    p.image_fit(b, r.inset(3., 3.), 1.);
                    let tag = rect(r.right() - 100., r.bottom() - 27., 94., 22.);
                    p.fill(tag, 10., dark.alpha(0.82));
                    p.text(&self.pictures[idx].size, tag, 12., 550, text, true);
                } else {
                    p.text(
                        if self.failed[i] {
                            "Unavailable"
                        } else {
                            "Loading…"
                        },
                        r,
                        14.,
                        500,
                        muted,
                        true,
                    );
                }
                if self.selected == Some(idx) || hover(r) {
                    p.stroke(
                        r,
                        12.,
                        2.,
                        accent.alpha(if self.selected == Some(idx) { 1. } else { 0.45 }),
                    );
                }
            }
            if !self.originals.is_empty() {
                button(
                    l.filter(0),
                    self.style.as_deref().unwrap_or("All styles"),
                    self.style.is_some(),
                    !self.busy,
                );
                button(
                    l.filter(1),
                    self.size.as_deref().unwrap_or("All sizes"),
                    self.size.is_some(),
                    !self.busy,
                );
            }
            button(l.prev, "‹", false, self.page > 0);
            button(l.next, "›", false, (self.page + 1) * PAGE < self.count());
            if self.count() > 0 {
                p.text(
                    &format!("{} / {}", self.page + 1, self.count().div_ceil(PAGE)),
                    l.next.offset(52., 0.),
                    13.,
                    550,
                    muted,
                    true,
                );
            }
            button(
                l.apply,
                if self.linked[self.role] {
                    "Replace image"
                } else {
                    "Apply"
                },
                true,
                self.selected.is_some() && !self.busy,
            );
        });
        p.unclip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancel_discards_a_late_download_and_key_text() {
        let (tx, rx) = mpsc::channel();
        let mut g = Gallery {
            open: true,
            game: Some(2),
            pending: Some(rx),
            ..Default::default()
        };
        tx.send(Event::Apply(vec![1])).unwrap();
        g.close();
        assert!(g.drain().is_none());
        let mut key = Gallery {
            open: true,
            ..Default::default()
        };
        key.character(65);
        assert_eq!(key.field, "A");
        key.close();
        assert!(key.field.is_empty());
    }
    #[test]
    fn selection_is_not_application_and_search_resets_it() {
        let mut g = Gallery {
            open: true,
            game: Some(0),
            target: Some(Choice {
                id: 9,
                name: "Demo".into(),
            }),
            ..Default::default()
        };
        g.tick(false, Instant::now());
        g.pictures.push(Picture {
            thumb: String::new(),
            url: String::new(),
            size: String::new(),
            style: String::new(),
        });
        g.thumbs[0] = Some(Bitmap::new(1, 1, vec![255; 4]));
        for (w, h) in [(684., 420.), (1440., 900.)] {
            let l = Layout::new(w, h, false);
            let r = l.tile(0);
            assert!(l.tile(5).bottom() < l.cancel.y);
            assert!(l.filter(1).right() < l.cancel.x);
            g.click(w, h, r.cx(), r.cy());
            assert_eq!(g.selected, Some(0));
            assert!(g.drain().is_none());
        }
        g.character(88);
        assert!(g.selected.is_none() && g.pictures.is_empty());
    }
    #[test]
    #[ignore = "requires a public SteamGridDB response fixture and CDN access"]
    fn gallery_cdn_preview_and_apply() {
        use windows::Win32::{Foundation::HWND, System::Com::*};
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        let dir = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        std::fs::create_dir(&dir).unwrap();
        println!("Gallery snapshots {}", dir.display());
        let renderer = crate::render::Renderer::new(HWND::default()).unwrap();
        let area = rect(0., 0., 960., 630.);
        let snapshot = |gallery: &Gallery, file: &str| {
            renderer
                .snapshot(&dir.join(file), area, 1., |p| {
                    p.fill(area, 0., rgb(0x252937));
                    gallery.paint(
                        p,
                        area.w,
                        area.h,
                        rect(875., 36., 42., 42.),
                        rect(254., 268., 52., 52.),
                    );
                })
                .unwrap();
        };
        let mut key = Gallery {
            open: true,
            status: "Optional. Free artwork sources work without a key.".into(),
            ..Default::default()
        };
        key.tick(false, Instant::now());
        snapshot(&key, "settings.png");
        let response: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var_os("LUMA_GRID_FIXTURE").unwrap()).unwrap(),
        )
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let mut g = Gallery {
            open: true,
            game: Some(0),
            target: Some(Choice {
                id: 1,
                name: "Celeste".into(),
            }),
            field: "Celeste".into(),
            pictures: steamgrid::pictures(&response["data"], Kind::Cover).unwrap(),
            wake: Some(std::sync::Arc::new(move || {
                let _ = tx.send(());
            })),
            ..Default::default()
        };
        g.tick(false, Instant::now());
        g.originals = g.pictures.clone();
        g.preview();
        let wait = |g: &mut Gallery| {
            while g.pending.is_some() {
                rx.recv_timeout(std::time::Duration::from_secs(22)).unwrap();
                if let Some(a) = g.drain() {
                    return Some(a);
                }
            }
            None
        };
        assert!(wait(&mut g).is_none());
        let i = g
            .thumbs
            .iter()
            .position(Option::is_some)
            .expect("No previews");
        let l = Layout::new(area.w, area.h, false);
        g.click(area.w, area.h, l.tile(i).cx(), l.tile(i).cy());
        snapshot(&g, "gallery.png");
        g.click(area.w, area.h, l.apply.cx(), l.apply.cy());
        let Some(Action::Apply(0, Kind::Cover, bytes)) = wait(&mut g) else {
            panic!("{}", g.status)
        };
        assert!(artwork::decode_bytes(&bytes, 512).is_some());
    }
}
