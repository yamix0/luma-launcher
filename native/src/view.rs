use crate::island::Island;
use crate::playback::StopState;
use crate::render::{rect, rgb, Canvas, Color, Rect};
use crate::{
    artwork::Artwork,
    library::{self, Game},
};
use std::ops::Range;

const GRID_TOP: f32 = 145.;
const GAP: f32 = 20.;
const LIME: Color = rgb(0xe8deff);
const TEXT: Color = rgb(0xf5f7ff);
const MUTED: Color = rgb(0x9aa5bd);
const PINK: Color = rgb(0xff94aa);
const INK: Color = rgb(0x0b0e15);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Library,
    Add,
    Game,
    Source,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Page {
    #[default]
    Main,
    Artwork,
    Launch,
    ChooseLaunch,
    Manage,
    ArtTools,
    ResetArt,
    Uninstall,
}
pub struct Editor {
    pub id: usize,
    pub collection: bool,
    pub text: String,
    pub select_all: bool,
}
impl Menu {
    pub fn items(self) -> &'static [&'static str] {
        match self {
            Self::Add => &[
                "Choose game file",
                "Scan libraries",
                "Review skipped games",
                "Deep scan…",
                "Deep scan saved folders",
            ],
            Self::Library => &["Scan libraries", "SteamGridDB API key", "Check for updates"],
            Self::Game => &[
                "Rename game",
                "Edit collection",
                "Artwork   ›",
                "Launch settings   ›",
                "Manage game   ›",
                "Hide game",
                "Remove from library",
            ],
            Self::Source => &[
                "All games",
                "Steam",
                "Epic Games",
                "Local",
                "Recent",
                "Hidden",
                "Removed",
                "Collections   ›",
            ],
        }
    }
}

// Exact critically damped motion in card units, independent of frame cadence.
struct Spring {
    value: f32,
    velocity: f32,
    last: std::time::Instant,
}
impl Spring {
    fn new(value: f32, now: std::time::Instant) -> Self {
        Self {
            value,
            velocity: 0.,
            last: now,
        }
    }
    fn step(&mut self, target: f32, rate: f32, now: std::time::Instant) -> bool {
        let dt = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        let offset = self.value - target;
        let drift = (self.velocity + rate * offset) * dt;
        let decay = (-rate * dt).exp();
        self.value = target + (offset + drift) * decay;
        self.velocity = (self.velocity - rate * drift) * decay;
        if (target - self.value).abs() < 0.0005 && self.velocity.abs() < 0.01 {
            self.value = target;
            self.velocity = 0.;
            false
        } else {
            true
        }
    }
}

#[derive(Default)]
struct LayoutMotion {
    transition: Option<(std::time::Instant, f32)>,
    phase: f32,
    ids: Vec<usize>,
    row_top: f32,
    // Only retain card bounds for the two visible viewports.
    row: Vec<(usize, Rect)>,
    grid: Vec<(usize, Rect)>,
}

pub struct View {
    pub games: Vec<Game>,
    pub shown: Vec<usize>,
    pub query: String,
    pub selected: usize,
    pub focused: bool,
    pub favorites: bool,
    pub scroll: f32,
    pub width: f32,
    pub height: f32,
    pub columns: usize,
    pub card: Rect,
    pub grid: Rect,
    pub field: Rect,
    pub favorite: Rect,
    pub library: Rect,
    pub all: bool,
    pub menu: Option<Menu>,
    pub island: Island,
    pub settings: crate::settings::Panel,
    pub guide: crate::welcome::Guide,
    pub adding: Island,
    pub searching: Island,
    more: Island,
    filter_panel: Island,
    layout: LayoutMotion,
    grid_scroll: Option<f32>,
    library_position: Option<(usize, usize)>,
    pub heart: crate::island::HeartBounce,
    play_island: crate::island::PlayIsland,
    stop_island: Island,
    pub stop_state: StopState,
    pub session_ms: u64,
    pub source: &'static str,
    pub group: Option<String>,
    pub groups: Vec<String>,
    pub group_page: Option<usize>,
    pub page: Page,
    pub editor: Option<Editor>,
    pub review: crate::review::Review,
    pub close_prompt: crate::close_prompt::Prompt,
    pub gallery: crate::gallery::Gallery,
    first: usize,
    glide: Option<Spring>,
    wheel_delta: f32,
    pointer: Option<(f32, f32)>,
    lifts: Vec<(usize, Spring)>,
    pub add: Rect,
    pub scan: Rect,
    pub update: Rect,
    pub update_label: Option<String>,
    pub scan_status: Option<String>,
    pub detail: bool,
    flight_origin: Option<(usize, Rect)>,
    pub playing: Option<usize>,
    pub waiting: bool,
    pub launch_hint: Option<&'static str>,
    pub elapsed: u64,
    pub error: Option<String>,
    pub hover: Option<usize>,
}

fn ramp(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
impl LayoutMotion {
    fn tick(&mut self, now: std::time::Instant, opening: bool) {
        let Some((start, from)) = self.transition else {
            return;
        };
        let seconds = now.saturating_duration_since(start).as_secs_f32();
        self.phase = if opening {
            from + seconds / 0.65
        } else {
            from - seconds / 0.56
        }
        .clamp(0., 1.);
        if self.phase == if opening { 1. } else { 0. } {
            self.transition = None;
        }
    }
    fn reveal(&self, rank: usize) -> f32 {
        // Limit the delay on wide displays so late rows finish in the same interval.
        let spacing = 0.44 / self.grid.len().saturating_sub(1).max(8) as f32;
        ramp((self.phase - 0.12 - spacing * rank as f32) / 0.44)
    }
}

impl View {
    pub fn new(games: Vec<Game>, width: f32, height: f32) -> Self {
        let shown = Vec::new();
        let mut v = Self {
            games,
            shown,
            query: String::new(),
            selected: 0,
            focused: false,
            favorites: false,
            scroll: 0.,
            width,
            height,
            columns: 1,
            card: Rect::default(),
            grid: Rect::default(),
            field: Rect::default(),
            favorite: Rect::default(),
            library: Rect::default(),
            all: false,
            source: "All games",
            group: None,
            groups: vec![],
            group_page: None,
            page: Page::Main,
            editor: None,
            review: Default::default(),
            close_prompt: Default::default(),
            gallery: Default::default(),
            first: 0,
            glide: None,
            wheel_delta: 0.,
            pointer: None,
            lifts: Vec::new(),
            menu: None,
            island: Island::default(),
            settings: Default::default(),
            guide: Default::default(),
            adding: Island::default(),
            searching: Island::default(),
            more: Default::default(),
            filter_panel: Default::default(),
            layout: Default::default(),
            grid_scroll: None,
            library_position: None,
            heart: Default::default(),
            play_island: Default::default(),
            stop_island: Default::default(),
            stop_state: Default::default(),
            session_ms: 0,
            add: Rect::default(),
            scan: Rect::default(),
            update: Rect::default(),
            update_label: None,
            scan_status: None,
            detail: false,
            flight_origin: None,
            playing: None,
            waiting: false,
            launch_hint: None,
            elapsed: 0,
            error: None,
            hover: None,
        };
        v.filter();
        v.resize(width, height);
        v
    }

    pub fn resize(&mut self, w: f32, h: f32) {
        self.layout = Default::default();
        self.reset_island();
        self.flight_origin = None;
        self.width = w;
        self.height = h;
        let pad = (w * 0.05).clamp(24., 96.);
        let width = (w - 2. * pad).max(1.);
        self.columns = if self.all {
            ((width + GAP) / (230. + GAP)).floor().max(1.) as usize
        } else if w < 940. {
            2
        } else if w > 1780. {
            4
        } else {
            3
        };
        let cw = (width + GAP) / self.columns as f32 - GAP;
        let ch = if self.all {
            cw * 9. / 16. + 58.
        } else {
            (cw * 0.5).min(h * 0.258)
        };
        self.card = rect(0., 0., cw, ch);
        let top = if self.all {
            GRID_TOP
        } else {
            h - ch - h * 0.05
        };
        self.grid = rect(pad, top, width, (h - top).max(1.));
        let y = (h * 0.046).clamp(18., 44.);
        let compact = w < 940.;
        self.scan = rect(w - pad - 42., y, 42., 42.);
        let add_w = if compact { 42. } else { 136. };
        self.add = rect(self.scan.x - 12. - add_w, y, add_w, 42.);
        let sw = (w * 0.16).clamp(165., 300.);
        self.field = rect(self.add.x - 12. - sw, y, sw, 42.);
        self.library = rect(pad + if compact { 125. } else { 175. }, y, 74., 42.);
        self.favorite = rect(
            self.library.right() + 4.,
            y,
            if compact { 42. } else { 90. },
            42.,
        );
        self.update = rect(self.scan.right() - 190., y + 46., 190., 24.);
        self.reveal();
    }

    pub fn reset_island(&mut self) {
        self.reset_cards();
        self.menu = None;
        self.filter_panel = Default::default();
        self.island = Island::default();
        self.adding = Island::default();
        self.searching = Island::default();
        self.more = Default::default();
        self.heart = Default::default();
    }

    pub fn show_all(&mut self, all: bool) {
        self.menu = None;
        self.detail = false;
        self.all = all;
        self.scroll = 0.;
        self.resize(self.width, self.height);
    }

    fn visible_covers(&self) -> Vec<(usize, Rect)> {
        self.range()
            .map(|i| {
                let mut r = self.slot(i);
                if self.all {
                    r.h -= 58.;
                }
                (i, r)
            })
            .collect()
    }
    pub fn switching(&self) -> bool {
        self.layout.transition.is_some()
    }
    pub fn visible_ids(&self) -> &[usize] {
        if self.switching() {
            &self.layout.ids
        } else {
            &self.shown[self.range()]
        }
    }
    pub fn toggle_layout(&mut self, motion: bool, now: std::time::Instant) {
        self.hover = None;
        let mut layout = std::mem::take(&mut self.layout);
        let opening = !self.all;
        if layout.transition.is_none() {
            layout.phase = if opening { 0. } else { 1. };
        }
        if opening {
            self.library_position = Some((self.first, self.selected));
            layout.row_top = self.grid.y;
            layout.row = self.visible_covers();
            self.show_all(true);
            if let Some(scroll) = self.grid_scroll {
                self.scroll_to(scroll);
            }
            layout.grid = self.visible_covers();
        } else {
            self.grid_scroll = Some(self.scroll);
            layout.grid = self.visible_covers();
            if let Some((first, selected)) = self.library_position.take() {
                self.first = first;
                self.selected = selected.min(self.shown.len().saturating_sub(1));
            }
            let saved = self.first;
            self.show_all(false);
            self.first = saved.min(self.shown.len().saturating_sub(self.columns));
            layout.row_top = self.grid.y;
            layout.row = self.visible_covers();
        }
        if motion {
            layout.ids.clear();
            layout
                .ids
                .extend(layout.grid.iter().map(|&(i, _)| self.shown[i]));
            for &(i, _) in &layout.row {
                let id = self.shown[i];
                if !layout.ids.contains(&id) {
                    layout.ids.push(id);
                }
            }
            layout.transition = Some((now, layout.phase));
            self.layout = layout;
        }
    }
    fn phase(&self) -> f32 {
        if self.switching() {
            self.layout.phase
        } else if self.all {
            1.
        } else {
            0.
        }
    }
    fn grid_fraction(&self) -> f32 {
        1. - (1. - self.phase()).powi(2)
    }
    fn row_top(&self) -> f32 {
        if self.switching() {
            self.layout.row_top
        } else {
            self.grid.y
        }
    }
    pub fn viewport(&self) -> Rect {
        if !self.switching() {
            return self.grid;
        }
        let y = self.row_top() + (GRID_TOP - self.row_top()) * self.grid_fraction();
        rect(self.grid.x, y, self.grid.w, self.height - y)
    }
    fn pitch(&self) -> f32 {
        self.card.h + GAP
    }
    pub fn limit(&self) -> f32 {
        if !self.all {
            return 0.;
        }
        (self.shown.len().div_ceil(self.columns) as f32 * self.pitch() - self.grid.h).max(0.)
    }
    pub fn scroll_to(&mut self, offset: f32) {
        self.scroll = offset.clamp(0., self.limit());
    }
    pub fn range(&self) -> Range<usize> {
        self.range_at(self.scroll)
    }
    pub fn range_at(&self, scroll: f32) -> Range<usize> {
        if !self.all {
            let start = self.row_position();
            return start.floor() as usize
                ..(start.ceil() as usize + self.columns).min(self.shown.len());
        }
        let first = ((scroll + GAP) / self.pitch()).floor() as usize * self.columns;
        let end = ((scroll + self.grid.h) / self.pitch()).ceil() as usize * self.columns;
        first.min(self.shown.len())..end.min(self.shown.len())
    }
    pub fn slot(&self, i: usize) -> Rect {
        if !self.all {
            return self.card.offset(
                self.grid.x + (i as f32 - self.row_position()) * (self.card.w + GAP),
                self.grid.y,
            );
        }
        self.card.offset(
            self.grid.x + (i % self.columns) as f32 * (self.card.w + GAP),
            self.grid.y + (i / self.columns) as f32 * self.pitch() - self.scroll,
        )
    }
    pub fn reveal(&mut self) {
        if !self.all {
            self.glide = None;
            self.wheel_delta = 0.;
            self.first = self
                .first
                .min(self.selected)
                .max((self.selected + 1).saturating_sub(self.columns))
                .min(self.shown.len().saturating_sub(self.columns));
            return;
        }
        let y = (self.selected / self.columns) as f32 * self.pitch();
        self.scroll_to(self.scroll.clamp((y + self.card.h - self.grid.h).min(y), y));
    }
    pub fn filter(&mut self) {
        self.reset_cards();
        self.grid_scroll = None;
        self.library_position = None;
        self.layout = Default::default();
        self.menu = None;
        self.first = 0;
        self.hover = None;
        self.detail = false;
        self.shown = library::search(&self.games, &self.query);
        if self.favorites {
            self.shown.retain(|&i| self.games[i].favorite);
        }
        self.shown.retain(|&i| {
            let g = &self.games[i];
            match self.source {
                "Removed" => g.removed,
                "Hidden" => g.hidden && !g.removed,
                _ if g.hidden || g.removed => false,
                "All games" => true,
                "Recent" => g.recent > 0,
                "Collection" => g.collection.as_ref() == self.group.as_ref(),
                source => g.source() == source,
            }
        });
        if self.source == "Recent" {
            self.shown
                .sort_by_key(|&i| std::cmp::Reverse(self.games[i].recent));
        }
        self.selected = 0;
        self.scroll = 0.;
    }
    pub fn refresh_after_scan(&mut self) {
        let previous = self.shown.get(self.selected).copied();
        let detail = self.detail;
        let scroll = self.scroll;
        self.filter();
        if let Some(index) = self.shown.iter().position(|&id| Some(id) == previous) {
            self.selected = index;
            self.detail = detail;
            self.scroll_to(scroll);
            if !self.all {
                self.reveal();
            }
        }
    }
    pub fn move_by(&mut self, step: isize) {
        if self.shown.is_empty() {
            return;
        }
        if !self.range().contains(&self.selected) {
            self.selected = self.range().start;
        } else {
            self.selected = self
                .selected
                .saturating_add_signed(step)
                .min(self.shown.len() - 1);
        }
        self.reveal();
    }
    fn row_position(&self) -> f32 {
        self.glide.as_ref().map_or(self.first as f32, |g| g.value)
    }
    fn reset_cards(&mut self) {
        self.clear_pointer();
        self.lifts.clear();
        self.glide = None;
        self.wheel_delta = 0.;
    }
    pub fn clear_pointer(&mut self) {
        self.pointer = None;
        self.hover = None;
    }
    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        if self.menu.is_some() {
            let changed = self.pointer != Some((x, y));
            self.pointer = Some((x, y));
            self.hover = None;
            return changed;
        }
        let play = self.play_button();
        let over = self.pointer.is_some_and(|(x, y)| play.contains(x, y));
        self.pointer = Some((x, y));
        let hit = if self.detail { None } else { self.hit(x, y) };
        let changed = hit != self.hover || over != play.contains(x, y);
        self.hover = hit;
        changed
    }
    pub fn wheel_row(&mut self, delta: f32, motion: bool, now: std::time::Instant) {
        if self.all || self.detail || self.switching() {
            return;
        }
        self.wheel_delta += delta;
        let steps = (self.wheel_delta / 120.).trunc() as isize;
        self.wheel_delta -= steps as f32 * 120.;
        let next = self
            .first
            .saturating_add_signed(steps)
            .min(self.shown.len().saturating_sub(self.columns));
        if next == self.first {
            return;
        }
        if motion {
            let g = self
                .glide
                .get_or_insert_with(|| Spring::new(self.first as f32, now));
            g.step(self.first as f32, 21., now);
            if (next as f32 - g.value) * g.velocity < 0. {
                g.velocity = 0.;
            }
        } else {
            self.glide = None;
        }
        self.first = next;
    }
    fn update_cards(&mut self, motion: bool, now: std::time::Instant) {
        if self
            .glide
            .as_mut()
            .is_some_and(|g| !g.step(self.first as f32, 21., now))
        {
            self.glide = None;
        }
        if self.menu.is_some() || self.detail || self.switching() {
            self.clear_pointer();
        }
        if let Some((x, y)) = self.pointer {
            self.pointer_move(x, y);
        }
        if !motion {
            self.lifts.clear();
            return;
        }
        if let Some(i) = self.hover {
            if !self.lifts.iter().any(|(id, _)| *id == i) {
                self.lifts.push((i, Spring::new(0., now)));
            }
        }
        self.lifts.retain_mut(|(i, s)| {
            let over = Some(*i) == self.hover;
            s.step(if over { 1. } else { 0. }, 34., now) || over
        });
    }
    fn lift(&self, i: usize) -> f32 {
        self.lifts
            .iter()
            .find(|(id, _)| *id == i)
            .map_or(0., |(_, s)| s.value)
    }
    pub fn cover(&self, i: usize) -> Rect {
        let mut r = self.slot(i);
        if self.all {
            r.h -= 58.;
        }
        let lift = self.lift(i);
        let grow = (r.w * 0.026).min(11.) * lift;
        r.inset(-grow, -grow * r.h / r.w.max(1.))
            .offset(0., -5. * lift)
    }
    pub fn card_clip(&self) -> Rect {
        let r = self.viewport();
        if self.switching() {
            return r;
        }
        let pad = if self.glide.is_some() { 0. } else { 16. };
        let top = if self.all && self.scroll > 0. {
            0.
        } else {
            14.
        };
        rect(r.x - pad, r.y - top, r.w + 2. * pad, r.h + top)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if self.detail
            || self.menu.is_some()
            || self.switching()
            || !self.card_clip().contains(x, y)
        {
            return None;
        }
        self.range().find(|&i| {
            self.cover(i).contains(x, y)
                || (self.grid.contains(x, y) && self.slot(i).contains(x, y))
        })
    }
    pub fn outline(&self) -> Option<Rect> {
        if self.switching() {
            return None;
        }
        let i = if self.all {
            self.hover.unwrap_or(self.selected)
        } else {
            self.selected
        };
        if (self.focused && self.all) || !self.range().contains(&i) {
            return None;
        }
        let r = self.cover(i);
        (self.slot(i).y >= self.grid.y && r.bottom() <= self.height).then_some(r.inset(-4., -4.))
    }
    pub fn view_button(&self) -> Rect {
        let extra = 42. * self.grid_fraction();
        rect(
            self.grid.right() - 218. - extra,
            self.viewport().y - 52.,
            122. + extra,
            36.,
        )
    }

    pub fn source_button(&self) -> Rect {
        rect(
            self.view_button().x - 142.,
            self.viewport().y - 52.,
            132.,
            36.,
        )
    }

    pub fn more_button(&self) -> Rect {
        self.heart_button().offset(64., 0.)
    }

    pub fn open_more(&mut self, page: Page) {
        self.page = page;
        self.menu = Some(Menu::Game);
        self.focused = false;
    }
    pub fn open_filter(&mut self) {
        self.group_page = None;
        self.menu = Some(Menu::Source);
    }
    pub fn show_groups(&mut self, page: usize) {
        if page == 0 {
            self.groups = self
                .games
                .iter()
                .filter(|g| !g.hidden && !g.removed)
                .filter_map(|g| g.collection.clone().filter(|s| !s.is_empty()))
                .collect();
            self.groups.sort();
            self.groups.dedup();
        }
        self.group_page = Some(page);
        self.menu = Some(Menu::Source);
    }
    pub fn managed_launch(&self) -> bool {
        self.shown
            .get(self.selected)
            .and_then(|id| self.games.get(*id))
            .is_some_and(|g| g.publisher_game().is_some())
    }
    pub fn launch_action(&self, index: usize) -> usize {
        if index >= 2 && self.managed_launch() {
            index + 1
        } else {
            index
        }
    }
    fn rows(&self, menu: Menu) -> &'static [&'static str] {
        match (menu, self.page) {
            (Menu::Game, Page::ChooseLaunch)
                if self
                    .shown
                    .get(self.selected)
                    .is_some_and(|&id| self.games[id].nearby.is_some()) =>
            {
                &[
                    "Launcher found",
                    "D   Try direct launch",
                    "L   Use Launcher.exe",
                    "Choose another…",
                    "Cancel",
                ]
            }
            (Menu::Game, Page::ChooseLaunch) => &[
                "Try another method",
                "D   Launch directly",
                "L   Choose launcher…",
                "Cancel",
            ],
            (Menu::Game, Page::Manage)
                if self
                    .shown
                    .get(self.selected)
                    .is_some_and(|&i| self.games[i].installed == Some(false)) =>
            {
                &[
                    "‹  Back",
                    "Open game folder",
                    "Locate missing game…",
                    "Uninstall game…",
                ]
            }
            (Menu::Game, Page::Manage) => &[
                "‹  Back",
                "Open game folder",
                "Repair game path…",
                "Uninstall game…",
            ],
            (Menu::Game, Page::Uninstall) => &["‹  Cancel", "Open uninstaller", "Open game folder"],
            (Menu::Game, Page::ArtTools) => &[
                "‹  Back",
                "Cover to background",
                "Background to cover",
                "Artwork sources",
                "Remove custom art   ›",
            ],
            (Menu::Game, Page::ResetArt) => &[
                "‹  Back",
                "Remove cover",
                "Remove background",
                "Remove logo",
                "Remove icon",
                "Reset all artwork",
            ],
            (Menu::Game, Page::Artwork) => &[
                "‹  Back",
                "Find artwork",
                "Choose cover",
                "Choose background",
                "Choose logo",
                "Browse SteamGridDB",
                "Manage artwork   ›",
            ],
            (Menu::Game, Page::Launch) if self.managed_launch() => &[
                "‹  Back",
                "Official launcher",
                "Choose launcher",
                "Track executable",
                "Reset tracking",
                "Auto Start",
                "Auto Close",
            ],
            (Menu::Game, Page::Launch) => &[
                "‹  Back",
                "Automatic launch",
                "Launch directly",
                "Choose launcher",
                "Track executable",
                "Reset tracking",
                "Find Launcher.exe",
            ],
            (Menu::Library, _) => self.settings.labels(),
            _ => menu.items(),
        }
    }
    pub fn row_count(&self, menu: Menu) -> usize {
        if menu == Menu::Source {
            if let Some(page) = self.group_page {
                let left = self.groups.len().saturating_sub(page);
                return 1 + left.clamp(1, 6) + usize::from(left > 6);
            }
        }
        if menu == Menu::Game && self.page == Page::Main && self.source == "Removed" {
            return 6;
        }
        self.rows(menu).len()
    }
    fn row_label(&self, menu: Menu, i: usize) -> &str {
        if menu == Menu::Game && self.page == Page::Uninstall && i == 1 {
            if let Some(game) = self.shown.get(self.selected).map(|&i| &self.games[i]) {
                return if game.steam.is_some() {
                    "Uninstall via Steam…"
                } else if game.epic.is_some() {
                    "Open Epic library"
                } else if game.portable {
                    "Portable · Show files"
                } else {
                    "Windows installed apps"
                };
            }
        }
        if menu == Menu::Game && self.page == Page::Launch && !self.managed_launch() {
            if let Some(g) = self
                .shown
                .get(self.selected)
                .and_then(|&id| self.games.get(id))
            {
                match (i, &g.trial) {
                    (2, Some(library::Trial::Direct)) => return "Try direct on Play",
                    (3, Some(library::Trial::Launcher(_))) => return "Try launcher on Play",
                    _ => {}
                }
            }
        }
        if menu == Menu::Game && self.page == Page::Launch && i == 1 {
            if let Some(game) = self
                .shown
                .get(self.selected)
                .and_then(|&id| self.games.get(id))
            {
                return match game.automatic_route() {
                    library::LaunchRoute::Direct => "Auto · Direct",
                    library::LaunchRoute::Ask => "Auto · Detect",
                    library::LaunchRoute::Publisher => "Official launcher",
                    _ => "Automatic launch",
                };
            }
        }
        if menu == Menu::Game && self.page == Page::Launch && i == 6 && self.managed_launch() {
            return if self.games[self.shown[self.selected]].auto_close {
                "Auto Close    On"
            } else {
                "Auto Close    Off"
            };
        }
        if menu == Menu::Game && self.page == Page::Launch && i == 5 && self.managed_launch() {
            return if self.games[self.shown[self.selected]].auto_start {
                "Auto Start    On"
            } else {
                "Auto Start    Off"
            };
        }
        if menu == Menu::Source {
            if let Some(page) = self.group_page {
                return match i {
                    0 => "‹  All filters",
                    7 => "Next collections   ›",
                    _ => self
                        .groups
                        .get(page + i - 1)
                        .map_or("No collections", String::as_str),
                };
            }
        }
        if menu == Menu::Game && self.page == Page::Main && i == 5 {
            if self.source == "Removed" {
                return "Restore to library";
            }
            if self.source == "Hidden" {
                return "Unhide game";
            }
        }
        self.rows(menu)[i]
    }
    fn row_height(&self, menu: Menu) -> f32 {
        if menu == Menu::Library {
            return ((self.height - self.scan.bottom() - 32.) / 6.).clamp(26., 40.);
        }
        if menu != Menu::Source {
            return 40.;
        }
        let anchor = self.source_button();
        let room = if self.all {
            self.height - anchor.bottom()
        } else {
            anchor.y
        };
        ((room - 20.) / self.row_count(menu) as f32).clamp(16., 40.)
    }
    pub fn menu_rect(&self, menu: Menu) -> Rect {
        let anchor = match menu {
            Menu::Library => self.scan,
            Menu::Add => self.add_anchor(),
            Menu::Game => self.more_button(),
            Menu::Source => self.source_button(),
        };
        if menu == Menu::Library {
            let width =
                (anchor.right() - self.favorite.right() - self.add.w - 116.).clamp(214., 304.);
            return rect(
                anchor.right() - width,
                anchor.bottom() + 8.,
                width,
                12. + 6. * self.row_height(menu),
            );
        }
        let height = 12. + self.row_height(menu) * self.row_count(menu) as f32;
        let y = match menu {
            Menu::Source if self.all => anchor.bottom() + 4.,
            Menu::Source => anchor.y - height - 4.,
            Menu::Game => {
                (anchor.cy() - height / 2.).clamp(8., (self.height - height - 8.).max(8.))
            }
            Menu::Library | Menu::Add => anchor.bottom() + 8.,
        };
        let x = if menu == Menu::Game {
            anchor.right()
        } else {
            anchor.right() - 214.
        };
        rect(x, y, 214., height)
    }

    pub fn menu_item(&self, x: f32, y: f32) -> Option<usize> {
        let menu = self.menu?;
        let bounds = self.menu_rect(menu);
        {
            let panel = self.menu_panel(menu)?;
            if panel.rows < 0.9 || !panel.bounds.contains(x, y) {
                return None;
            }
        }
        if !bounds.contains(x, y) || y < bounds.y + 6. {
            return None;
        }
        let index = ((y - bounds.y - 6.) / self.row_height(menu)) as usize;
        if menu == Menu::Game && self.page == Page::ChooseLaunch && index == 0 {
            return None;
        }
        (index < self.row_count(menu)).then_some(index)
    }

    pub fn moving(&self) -> bool {
        self.guide.moving()
            || self.settings.slide.is_some()
            || self.settings.switch.is_some()
            || self.close_prompt.moving()
            || self.gallery.moving()
            || self.review.moving()
            || self.glide.is_some()
            || self
                .lifts
                .iter()
                .any(|(i, s)| Some(*i) != self.hover || s.value != 1. || s.velocity != 0.)
            || self.switching()
            || self.filter_panel.active()
            || self.island.active()
            || self.adding.active()
            || self.searching.active()
            || self.play_island.active()
            || self.stop_island.active()
            || self.more.active()
            || self.heart.active()
    }
    pub fn sync_islands(&mut self, motion: bool, now: std::time::Instant) {
        self.guide.tick(now, motion);
        self.settings.tick(now, motion);
        self.close_prompt.tick(motion, now);
        self.gallery.tick(motion, now);
        self.review.tick(motion, now);
        self.update_cards(motion, now);
        let selected = self
            .shown
            .get(self.selected)
            .copied()
            .filter(|_| self.detail || !self.all);
        self.heart.update(selected, motion, now);
        if selected.is_none() {
            self.more = Default::default();
            if self.menu == Some(Menu::Game) {
                self.menu = None;
            }
        }
        self.more.sync(self.menu == Some(Menu::Game), motion, now);
        self.filter_panel
            .sync(self.menu == Some(Menu::Source), motion, now);
        self.play_island
            .update(self.playing, self.waiting, motion, now);
        let hovered = self.menu.is_none()
            && self
                .pointer
                .is_some_and(|(x, y)| self.play_button().contains(x, y));
        let show_stop = match self.stop_state {
            StopState::Unavailable => false,
            StopState::Ready => hovered,
            _ => true,
        };
        self.stop_island.sync(
            show_stop && self.playing.is_some() && !self.waiting,
            motion,
            now,
        );
        self.stop_island.tick(now);
        self.island
            .sync(self.menu == Some(Menu::Library), motion, now);
        self.adding.sync(self.menu == Some(Menu::Add), motion, now);
        self.searching.sync(
            self.focused && !self.detail && self.menu.is_none(),
            motion,
            now,
        );
    }
    pub fn tick_islands(&mut self, now: std::time::Instant) {
        self.layout.tick(now, self.all);
        self.filter_panel.tick(now);
        self.more.tick(now);
        self.island.tick(now);
        self.adding.tick(now);
        self.searching.tick(now);
    }
    pub fn menu_panel(&self, menu: Menu) -> Option<crate::island::Panel> {
        match menu {
            Menu::Game => {
                let button = self.more_button();
                let rows = self.menu_rect(menu);
                self.more
                    .morph(button, rect(button.x, rows.y, button.w + rows.w, rows.h))
            }
            Menu::Library => self.island.panel(self.scan, self.menu_rect(menu)),
            Menu::Add => {
                let mut panel = self.adding.panel(self.add_anchor(), self.menu_rect(menu))?;
                // Keep room for the search icon and clear button while swapping menus.
                let left = panel.bounds.x.max(self.favorite.right() + 8. + 79. + 12.);
                panel.bounds.w = panel.bounds.right() - left;
                panel.bounds.x = left;
                Some(panel)
            }
            Menu::Source => {
                let button = self.source_button();
                let rows = self.menu_rect(menu);
                let top = rows.y.min(button.y);
                self.filter_panel.morph(
                    button,
                    rect(
                        rows.x,
                        top,
                        rows.w,
                        rows.bottom().max(button.bottom()) - top,
                    ),
                )
            }
        }
    }
    fn add_anchor(&self) -> Rect {
        let left = self
            .menu_panel(Menu::Library)
            .map_or(self.scan.x, |p| p.bounds.x);
        self.add.offset(left - self.scan.x, 0.)
    }
    pub fn header_controls(&self) -> (Rect, Rect) {
        let anchor = self.add_anchor();
        let mut add = self.menu_panel(Menu::Add).map_or(anchor, |p| p.bounds);
        add.h = 42.;
        let right = add.x - 12.;
        let limit = self.favorite.right() + 8.;
        let growth = (self.field.x - limit).clamp(0., 156.) * self.searching.expansion();
        let x = (right - self.field.w - growth).max(limit);
        (rect(x, self.field.y, right - x, self.field.h), add)
    }

    pub fn paint_menu(&self, p: &Canvas) {
        for kind in [Menu::Library, Menu::Add, Menu::Game, Menu::Source] {
            let Some(panel) = self.menu_panel(kind) else {
                continue;
            };
            let settings = kind == Menu::Library;
            let icon = if settings {
                self.scan
            } else {
                self.add_anchor()
            };

            let radius = panel.radius;
            let a = panel.opacity;
            for spread in [8., 4., 2.] {
                p.fill(
                    panel.bounds.inset(-spread, -spread).offset(0., 3.),
                    radius + spread,
                    Color::BLACK.alpha(0.07 * a),
                );
            }
            p.fill(panel.bounds, radius, rgb(0x687083).alpha(0.24 * (1. - a)));
            p.fill(panel.bounds, radius, rgb(0x11121c).alpha(0.98 * a));
            p.stroke(panel.bounds, radius, 1., TEXT.alpha(0.16));
            if kind == Menu::Source {
                let button = self.source_button();
                self.paint_filter(p, rect(panel.bounds.x, button.y, panel.bounds.w, button.h));
                if panel.rows > 0. {
                    let rows = self.menu_rect(kind);
                    let top = rows.y.max(panel.bounds.y);
                    let bottom = rows.bottom().min(panel.bounds.bottom());
                    if bottom > top {
                        p.clip(rect(panel.bounds.x, top, panel.bounds.w, bottom - top));
                        self.paint_menu_rows(p, kind, rows, panel.rows);
                        p.unclip();
                    }
                }
                continue;
            }
            if kind == Menu::Game {
                let button = self.more_button();
                p.icon('\u{e712}', button, 20., TEXT);
                if panel.rows > 0. {
                    p.clip(panel.bounds.inset(5., 5.));
                    p.fill(
                        rect(
                            button.right(),
                            panel.bounds.y + 16.,
                            1.,
                            panel.bounds.h - 32.,
                        ),
                        0.,
                        TEXT.alpha(0.12 * panel.rows),
                    );
                    self.paint_menu_rows(p, kind, self.menu_rect(kind), panel.rows);
                    p.unclip();
                }
                continue;
            }
            p.icon(
                if settings { '\u{e9e9}' } else { '\u{e710}' },
                rect(
                    if settings { icon.x } else { panel.bounds.x },
                    icon.y,
                    42.,
                    42.,
                ),
                17.,
                TEXT,
            );
            p.clip(panel.bounds);
            let header_x = if settings { 18. } else { 39. };
            let header = rect(
                panel.bounds.x + header_x,
                self.scan.y,
                (panel.bounds.w - header_x - if settings { 42. } else { 8. }).max(0.),
                42.,
            );
            let alpha = if !settings && icon.w > 50. {
                1.
            } else {
                panel.rows
            };
            label(
                p,
                if settings {
                    self.settings.title()
                } else {
                    "Add game"
                },
                header,
                15.,
                700,
                TEXT.alpha(alpha),
            );
            if panel.rows > 0. {
                p.fill(
                    rect(
                        panel.bounds.x + 18.,
                        self.scan.bottom() + 2.,
                        panel.bounds.w - 36.,
                        1.,
                    ),
                    0.,
                    TEXT.alpha(0.10 * panel.rows),
                );
                let mut rows = self.menu_rect(kind);
                rows.x = panel.bounds.x;
                if settings {
                    self.paint_settings(p, rows, panel.rows);
                } else {
                    self.paint_menu_rows(p, kind, rows, panel.rows);
                }
            }
            p.unclip();
        }
    }

    fn paint_settings(&self, p: &Canvas, bounds: Rect, opacity: f32) {
        use crate::settings::Page::*;
        let s = &self.settings;
        let Some(profile) = &s.profile else { return };
        let t = if s.slide.is_some() { s.progress } else { 1. };
        let a = opacity * t;
        let h = self.row_height(Menu::Library);
        let page = s.page;
        let narrow = bounds.w < 250.;
        let x = bounds.x + 6. + (1. - t) * 12.;
        let right = bounds.right() - 20.;
        for (i, name) in s.labels().iter().enumerate() {
            let row = rect(x, bounds.y + 6. + i as f32 * h, bounds.w - 12., h);
            let back = page != Home && i == 0;
            let disabled = matches!((page, i), (About, 1) | (Notes, 1..=3))
                || (page == About && i == 3 && !s.installed)
                || (page == General && i == 3 && s.startup.is_none())
                || (matches!(page, Folders | Excluded) && i > 1 && s.folders(profile).is_empty());
            if !disabled
                && (s.selected == Some(i) || self.pointer.is_some_and(|(x, y)| row.contains(x, y)))
            {
                p.fill(row, 10., LIME.alpha(0.12 * a));
            }
            let mut left = row.x + 12.;
            if page == Home || back {
                let icon = if back {
                    '\u{e72b}'
                } else {
                    [
                        '\u{e713}', '\u{e790}', '\u{e8f1}', '\u{e91b}', '\u{e946}', '\u{e72c}',
                    ][i]
                };
                p.icon(icon, rect(left, row.y, 18., h), 15., LIME.alpha(a));
                left += 29.;
            }
            let toggle = s.toggle(i).map(|(_, v)| v).or_else(|| {
                if page == General && i == 3 {
                    s.startup
                } else {
                    None
                }
            });
            let value = match (page, i) {
                (General, 1) => {
                    if profile.tray {
                        "Tray"
                    } else if profile.ask {
                        "Ask"
                    } else {
                        "Exit"
                    }
                }
                (General, 3) if disabled => "—",
                (About, 1) => env!("CARGO_PKG_VERSION"),
                (About, 3) if disabled => "—",
                (Home, 5) => "F5",
                _ => "",
            };
            let limit = if page == About && i == 1 {
                96.
            } else if toggle.is_some() || !value.is_empty() {
                46.
            } else {
                17.
            };
            let name = if page == About && i == 3 {
                self.update_label.as_deref().unwrap_or(name)
            } else {
                *name
            };
            let color = if page == Install && i == 1 {
                LIME
            } else if back {
                MUTED
            } else if matches!(page, Folders | Excluded) && i == 4 {
                PINK
            } else {
                TEXT
            };
            label(
                p,
                name,
                rect(left, row.y, right - left - limit, h),
                if narrow { 13. } else { 15. },
                550,
                color.alpha(if disabled { a * 0.54 } else { a }),
            );
            if let Some(on) = toggle {
                let progress = if self.settings.switch.is_some_and(|(index, _)| index == i) {
                    self.settings.travel
                } else {
                    1.
                };
                let pos = if on { progress } else { 1. - progress };
                p.fill(
                    rect(right - 34., row.cy() - 10., 34., 20.),
                    10.,
                    if on {
                        LIME.alpha(a)
                    } else {
                        TEXT.alpha(a * 0.2)
                    },
                );
                p.circle(
                    right - 24. + pos * 14.,
                    row.cy(),
                    7.,
                    if on { INK.alpha(a) } else { TEXT.alpha(a) },
                );
            } else if !value.is_empty() {
                center(
                    p,
                    value,
                    rect(right - limit, row.y, limit + 2., h),
                    13.,
                    600,
                    LIME.alpha(a),
                );
            } else if (page == Home && i < 5) || (page == Library && matches!(i, 3 | 4)) {
                p.icon(
                    '\u{e76c}',
                    rect(right - 14., row.y, 14., h),
                    12.,
                    MUTED.alpha(a),
                );
            }
        }
        let hint = match page {
            Install => "Your library will be kept.".into(),
            Notes => format!("Luma {} · Windows x64", env!("CARGO_PKG_VERSION")),
            ClearCache => "Custom artwork will be kept.".into(),
            Cache => "Only downloaded images.".into(),
            Folders | Excluded => s
                .folders(profile)
                .get(s.folder)
                .map(|path| {
                    format!(
                        "{}/{}   {}",
                        s.folder + 1,
                        s.folders(profile).len(),
                        path.display()
                    )
                })
                .unwrap_or_else(|| "No saved folders".into()),
            General if !s.installed => "Startup requires an installed copy.".into(),
            General => "Choose Ask, Tray or Exit when closing.".into(),
            Appearance => "Turn animations off for reduced motion.".into(),
            Artwork => "Manual artwork always takes priority.".into(),
            About if !s.installed => "Portable build · Updates in installed builds".into(),
            About => "Updates are verified before install.".into(),
            _ => return,
        };
        let y = bounds.y + 6. + h * s.labels().len() as f32;
        p.fill(
            rect(x + 12., y + 2., bounds.w - 36., 1.),
            0.,
            TEXT.alpha(a * 0.1),
        );
        label(
            p,
            &hint,
            rect(x + 12., y + 4., bounds.w - 36., bounds.bottom() - y - 8.),
            12.,
            450,
            MUTED.alpha(a),
        );
    }

    fn paint_menu_rows(&self, p: &Canvas, menu: Menu, bounds: Rect, opacity: f32) {
        let h = self.row_height(menu);
        for i in 0..self.row_count(menu) {
            let item = self.row_label(menu, i);
            let row = rect(
                bounds.x + 6.,
                bounds.y + 6. + i as f32 * h,
                bounds.w - 12.,
                h,
            );
            if menu == Menu::Game && self.page == Page::ChooseLaunch && i == 0 {
                label(p, item, row.inset(12., 0.), 13., 600, MUTED.alpha(opacity));
                continue;
            }
            if menu == Menu::Source && self.group_page.is_none() && item == self.source {
                p.fill(row, 10., LIME.alpha(0.12 * opacity));
            }
            if self.menu == Some(menu) && self.pointer.is_some_and(|(x, y)| row.contains(x, y)) {
                p.fill(row.inset(0., 1.), 10., LIME.alpha(opacity * 0.12));
            }
            if menu == Menu::Game && self.page == Page::Launch {
                if let Some(g) = self
                    .shown
                    .get(self.selected)
                    .and_then(|&id| self.games.get(id))
                {
                    let active = match self.launch_action(i) {
                        1 => (self.managed_launch() || !g.direct) && g.launcher.is_none(),
                        2 => g.direct,
                        3 => g.launcher.is_some() && !g.direct,
                        4 => g.watch.is_some(),
                        6 => self.managed_launch() && g.auto_start,
                        7 => g.auto_close,
                        _ => false,
                    };
                    if active {
                        p.circle(row.right() - 12., row.cy(), 3.5, LIME.alpha(opacity));
                    }
                }
            }
            let color = if menu == Menu::Game && item == "Remove from library" {
                PINK
            } else {
                TEXT
            };
            label(p, item, row.inset(12., 0.), 15., 550, color.alpha(opacity));
        }
    }

    pub fn editor_rect(&self) -> Rect {
        rect(self.width / 2. - 228., self.height / 2. - 101., 456., 202.)
    }
    pub fn paint_editor(&self, p: &Canvas) {
        let Some(edit) = &self.editor else { return };
        let r = self.editor_rect();
        p.fill(p.area(), 0., Color::BLACK.alpha(0.58));
        p.fill(r, 26., rgb(0x171923));
        p.stroke(r, 26., 1., TEXT.alpha(0.18));
        label(
            p,
            if edit.collection {
                "Edit collection"
            } else {
                "Rename game"
            },
            rect(r.x + 24., r.y + 14., 405., 34.),
            20.,
            700,
            TEXT,
        );
        let field = rect(r.x + 24., r.y + 61., 408., 44.);
        p.fill(
            field,
            14.,
            LIME.alpha(if edit.select_all { 0.18 } else { 0.06 }),
        );
        p.stroke(field, 14., 1., LIME.alpha(0.65));
        p.clip(field.inset(10., 0.));
        let mut visible = edit.text.as_str();
        while !visible.is_empty() && p.measure(visible, 16., 500) > 374. {
            visible = &visible[visible.chars().next().unwrap().len_utf8()..];
        }
        label(
            p,
            &format!("{visible}│"),
            field.inset(12., 0.),
            16.,
            500,
            TEXT,
        );
        p.unclip();
        label(
            p,
            if edit.collection {
                "Leave empty to clear the collection"
            } else {
                "Enter to save   ·   Esc to cancel"
            },
            rect(r.x + 24., r.y + 107., 400., 24.),
            13.,
            450,
            MUTED,
        );
        let save = rect(r.right() - 128., r.bottom() - 56., 104., 36.);
        p.fill(save, 18., LIME);
        center(p, "Save", save, 15., 650, INK);
        center(p, "Cancel", save.offset(-112., 0.), 15., 550, TEXT);
    }
    pub fn paint_header(&self, p: &Canvas, art: &Artwork) {
        let w = self.width;
        let x = self.grid.x;
        let fade = ramp(self.phase() / 0.26);
        if self.shown.is_empty() {
            p.fill(p.area(), 0., INK);
        } else if fade > 0. {
            p.fill(p.area(), 0., INK.alpha(fade));
            if let Some(bg) = self
                .shown
                .get(self.selected)
                .and_then(|&id| art.backdrop(id))
            {
                p.image(bg, p.area(), 0., 0.49 * fade);
                p.fill_gradient(
                    p.area(),
                    0.,
                    &[(0., INK.alpha(0.12 * fade)), (1., INK.alpha(0.92 * fade))],
                    false,
                );
            }
        }
        let y = self.library.y;
        let mark = rect(x, y + 6., 36., 30.);
        p.brand(mark, rgb(0xffd7d1));
        label(p, "LUMA", rect(x + 46., y, 88., 42.), 24., 900, TEXT);
        for (button, selected, title) in [
            (self.library, !self.favorites, "Library"),
            (self.favorite, self.favorites, "Favorites"),
        ] {
            let color = if selected { TEXT } else { rgb(0xc1c5d1) };
            if button.w < 50. {
                p.icon('\u{e006}', button, 18., color);
            } else {
                center(p, title, button, 15., 600, color);
            }
            if selected {
                p.fill(
                    rect(button.cx() - 13., button.bottom() - 2., 26., 3.),
                    1.5,
                    LIME,
                );
            }
        }
        if self
            .island
            .panel(self.scan, self.menu_rect(Menu::Library))
            .is_none()
        {
            pill(p, self.scan);
            p.icon('\u{e9e9}', self.scan, 17., TEXT);
        }
        let (s, add) = self.header_controls();
        if self.menu_panel(Menu::Add).is_none() {
            pill(p, add);
            p.icon('\u{e710}', rect(add.x + 5., y, 32., 42.), 17., TEXT);
            if add.w > 50. {
                label(
                    p,
                    "Add game",
                    rect(add.x + 39., y, add.w - 39., 42.),
                    15.,
                    700,
                    TEXT,
                );
            }
        }
        pill(p, s);
        let focus = self.searching.expansion().min(1.);
        if focus > 0. {
            p.fill(s, 21., INK.alpha(0.68 * focus));
            p.stroke(s, 21., 1.5, LIME.alpha(focus));
        }
        p.icon('\u{e721}', rect(s.x + 10., y, 28., 42.), 16., TEXT);
        let text = rect(s.x + 44., y, (s.w - 79.).max(1.), 42.);
        if self.query.is_empty() {
            if s.w >= 120. {
                label(
                    p,
                    if s.w < 165. { "Search" } else { "Search games" },
                    text,
                    14.,
                    450,
                    rgb(0xdadce6),
                );
            }
        } else {
            p.icon('\u{e711}', rect(s.right() - 34., y, 30., 42.), 13., TEXT);
        }
        if self.focused || !self.query.is_empty() {
            let tw = p.measure(&self.query, 14., 500);
            let dx = (tw - text.w + 2.).max(0.);
            p.clip(text);
            p.text(&self.query, text.offset(-dx, 0.), 14., 500, TEXT, false);
            if self.focused {
                p.fill(rect(text.x + tw - dx, text.cy() - 9., 1.5, 18.), 0., LIME);
            }
            p.unclip();
        }
        if let Some(action) = self
            .update_label
            .as_deref()
            .filter(|s| *s != "Up to date" && *s != "Checking…")
        {
            center(p, action, self.update, 13., 600, LIME);
        }
        if let Some(message) = self.error.as_deref().or(self
            .scan_status
            .as_deref()
            .filter(|s| *s != "Library up to date"))
        {
            label(
                p,
                message,
                rect(x, y + 48., self.update.x - x - 8., 22.),
                14.,
                550,
                if self.error.is_some() { PINK } else { TEXT },
            );
        }
        if self.shown.is_empty() {
            let message = if !self.query.is_empty() {
                "No matching games"
            } else if self.source != "All games" {
                "No games in this filter"
            } else if self.favorites {
                "No favorites yet"
            } else {
                "Your library is empty"
            };
            center(
                p,
                message,
                rect(0., self.height * 0.4, w, 46.),
                26.,
                700,
                TEXT,
            );
            if self.games.is_empty() {
                center(
                    p,
                    "Scan Steam and Epic Games or select Add game",
                    rect(0., self.height * 0.4 + 48., w, 32.),
                    15.,
                    400,
                    MUTED,
                );
            }
        }
        let bar = self.viewport().y - 52.;
        let heading = if self.favorites {
            "Favorites"
        } else {
            "My games"
        };
        label(p, heading, rect(x, bar, 123., 36.), 20., 800, TEXT);
        let count = self.shown.len().to_string();
        let cx = x + p.measure(heading, 20., 800) + 10.;
        let badge = rect(cx, bar + 5., (count.len() as f32 * 8. + 16.).max(26.), 26.);
        p.fill(badge, 13., TEXT.alpha(0.08));
        center(p, &count, badge, 13., 600, MUTED);
        let view = self.view_button();
        pill(p, view);
        let fraction = self.grid_fraction();
        p.fill(view, 18., LIME.alpha(0.12 * fraction));
        let icon = rect(view.x + 8., bar, 26., 36.);
        p.icon('\u{e80a}', icon, 15., TEXT.alpha(1. - fraction));
        p.icon('\u{e70e}', icon, 15., TEXT.alpha(fraction));
        label(
            p,
            if self.grid_fraction() >= 0.5 {
                "Back to library"
            } else {
                "View all"
            },
            rect(view.x + 38., bar, view.w - 40., 36.),
            14.,
            650,
            TEXT.alpha((self.grid_fraction() * 2. - 1.).abs()),
        );
        let source = self.source_button();
        if self.menu_panel(Menu::Source).is_none() {
            pill(p, source);
            self.paint_filter(p, source);
        }
        self.paint_arrows(p);
    }
    fn paint_filter(&self, p: &Canvas, source: Rect) {
        let bar = source.y;

        label(
            p,
            if self.filter_panel.expansion() > 0.55 {
                "Filter games"
            } else {
                self.group.as_deref().unwrap_or(self.source)
            },
            rect(source.x + 13., bar, source.w - 36., 36.),
            14.,
            600,
            TEXT,
        );
        p.icon(
            if self.menu == Some(Menu::Source) {
                '\u{e70e}'
            } else {
                '\u{e70d}'
            },
            rect(source.right() - 30., bar, 22., 36.),
            12.,
            TEXT,
        );
    }
    fn paint_arrows(&self, p: &Canvas) {
        for forward in [false, true] {
            let button = rect(
                self.grid.right() - if forward { 36. } else { 82. },
                self.viewport().y - 52.,
                36.,
                36.,
            );
            pill(p, button);
            let available = if !self.all {
                if forward {
                    self.first + self.columns < self.shown.len()
                } else {
                    self.first > 0
                }
            } else if forward {
                self.selected + 1 < self.shown.len()
            } else {
                self.selected > 0
            };
            p.icon(
                if forward { '\u{e76c}' } else { '\u{e76b}' },
                button,
                15.,
                if available { TEXT } else { MUTED.alpha(0.45) },
            );
        }
    }
    pub fn paint_cards(&self, p: &Canvas, art: &Artwork, skip: Option<usize>) {
        if !self.switching() {
            let hover = self.hover.filter(|i| self.range().contains(i));
            for i in self.range().filter(|i| Some(*i) != hover).chain(hover) {
                if skip == Some(i) {
                    continue;
                }
                let r = self.cover(i);
                let lift = self.lift(i);
                if lift > 0. {
                    for spread in [3., 7., 11.] {
                        p.fill(
                            r.inset(-spread, -spread).offset(0., 5.),
                            16. + spread,
                            Color::BLACK.alpha(0.13 * lift),
                        );
                    }
                }
                let enter = self
                    .guide
                    .card_progress(i.saturating_sub(self.range().start));
                self.paint_card(p, art, i, r.offset(0., (1. - enter) * 20.), self.all, enter);
                if lift > 0. {
                    p.stroke(r, 16., 1.4, TEXT.alpha(0.48 * lift));
                }
            }
            return;
        }
        let row = 1. - ramp(self.phase() / 0.24);
        if row > 0. {
            for &(i, r) in &self.layout.row {
                self.paint_card(p, art, i, r.offset(0., 24. * (1. - row)), false, row);
            }
        }
        for (rank, &(i, r)) in self.layout.grid.iter().enumerate() {
            let opacity = self.layout.reveal(rank);
            if opacity > 0. {
                let lift = self.viewport().y - GRID_TOP + 28. * (1. - opacity);
                let bounds = r
                    .offset(0., lift)
                    .inset(5. * (1. - opacity), 3. * (1. - opacity));
                self.paint_card(p, art, i, bounds, true, opacity);
            }
        }
    }
    fn paint_card(&self, p: &Canvas, art: &Artwork, i: usize, r: Rect, grid: bool, alpha: f32) {
        let Some(&id) = self.shown.get(i) else {
            return;
        };
        let game = &self.games[id];
        let tone = rgb([0x434971, 0x36535e, 0x633c54, 0x514568, 0x32466a, 0x634e3f][id % 6]);
        p.fill(r, 16., tone.alpha(alpha));
        if let Some(pic) = art.get(id) {
            if art.is_icon(id) {
                p.image_fit(pic, r.inset(42., 36.).offset(0., -10.), alpha)
            } else {
                p.image(pic, r, 16., alpha)
            }
        } else {
            center(
                p,
                &game.initials,
                r.offset(0., -12.),
                34.,
                700,
                TEXT.alpha(0.75 * alpha),
            );
        }
        p.fill_gradient(
            r,
            16.,
            &[
                (0., Color::BLACK.alpha(0.04 * alpha)),
                (0.42, Color::BLACK.alpha(0.02 * alpha)),
                (1., rgb(0x050913).alpha(0.84 * alpha)),
            ],
            false,
        );
        p.stroke(r, 16., 1., TEXT.alpha(0.13 * alpha));
        let (inset, y, h, size, weight) = if grid {
            (2., 8., 28., 17., 650)
        } else {
            (22., -52., 40., 21., 800)
        };
        label(
            p,
            &game.title,
            rect(r.x + inset, r.bottom() + y, r.w - 2. * inset, h),
            size,
            weight,
            TEXT.alpha(alpha),
        );
        let t = if grid { alpha } else { 0. };
        if t <= 0. {
            return;
        }
        let source = game.source();
        let meta = if self.playing == Some(id) {
            if self.waiting {
                "Launching…".into()
            } else {
                format!("Running · {}", session_time(self.session_ms))
            }
        } else if game.play_ms > 0 {
            format!("{}   ·   {}", source, duration(game.play_ms))
        } else {
            source.into()
        };
        label(
            p,
            &meta,
            rect(r.x + 2., r.bottom() + 36., r.w - 4., 21.),
            13.,
            500,
            if self.playing == Some(id) {
                LIME.alpha(t)
            } else {
                MUTED.alpha(t)
            },
        );
        if game.favorite {
            let heart = rect(r.right() - 42., r.y + 12., 30., 30.);
            p.fill(heart, 15., rgb(0x0b1020).alpha(0.78 * t));
            p.icon('\u{eb52}', heart, 16., PINK.alpha(t));
        }
    }
    pub fn thumb(&self) -> Option<Rect> {
        if !self.switching() && self.limit() > 0. {
            let h = (self.grid.h * self.grid.h / (self.grid.h + self.limit())).max(32.);
            let y = self.grid.y + (self.grid.h - h) * self.scroll / self.limit();
            return Some(rect(self.width - self.grid.x / 2., y, 4., h));
        }
        None
    }

    pub fn open_detail(&mut self, index: usize) {
        if index >= self.shown.len() {
            return;
        }
        self.layout = Default::default();
        self.selected = index;
        if self.all && !self.range().contains(&index) {
            self.reveal();
        }
        self.flight_origin = self.all.then(|| (self.shown[index], self.cover(index)));
        self.detail = true;
        self.focused = false;
        self.hover = None;
        self.error = None;
    }

    pub fn back(&mut self) {
        self.detail = false;
        self.error = None;
        let Some(&current) = self.shown.get(self.selected) else {
            return;
        };
        if self.favorites && !self.games[current].favorite {
            self.shown.retain(|id| *id != current);
            self.selected = self.selected.min(self.shown.len().saturating_sub(1));
        }
        if self.all {
            self.scroll_to(self.scroll);
            if !self.range().contains(&self.selected) && !self.shown.is_empty() {
                self.reveal();
            }
        } else {
            self.reveal();
        }
    }

    pub fn back_button(&self) -> Rect {
        rect(self.grid.x, 32., 168., 44.)
    }
    pub fn play_button(&self) -> Rect {
        let y = if self.detail || self.all && !self.switching() {
            self.height - 130.
        } else {
            (self.row_top() * 0.62).max(220.).min(self.row_top() - 112.)
        };
        rect(
            self.grid.x,
            y,
            self.play_island.width() + self.stop_island.expansion() * 14.,
            52.,
        )
    }
    pub fn heart_button(&self) -> Rect {
        rect(
            self.play_button().right() + 14.,
            self.play_button().y,
            52.,
            52.,
        )
    }
    pub fn adjacent(&self, forward: bool) -> Rect {
        if !self.detail {
            return rect(
                self.grid.right() - if forward { 36. } else { 82. },
                self.viewport().y - 52.,
                36.,
                36.,
            );
        }
        rect(
            self.grid.right() - if forward { 44. } else { 100. },
            32.,
            44.,
            44.,
        )
    }

    pub fn flight_card(&self, art: &Artwork, hero: &crate::hero::Hero) -> Option<Rect> {
        let &id = self.shown.get(self.selected)?;
        if !self.all
            || !hero.transitioning()
            || art.is_icon(id)
            || art.get(id).is_none()
            || !self.range().contains(&self.selected)
        {
            return None;
        }
        let slot = self.cover(self.selected);
        let (_, origin) = self.flight_origin.filter(|(game, _)| *game == id)?;
        Some(hero.return_origin(origin, slot))
    }
    pub fn paint_flight(&self, p: &Canvas, art: &Artwork, hero: &crate::hero::Hero, origin: Rect) {
        let id = self.shown[self.selected];
        let Some(cover) = art.get(id) else {
            return;
        };
        let target = hero.image_bounds(rect(
            self.width * 0.17,
            0.,
            self.width * 0.83,
            self.height * 0.87,
        ));
        let r = hero.bounds(origin, target);
        let radius = 16. * (1. - hero.detail);
        p.clip(hero.bounds(self.card_clip(), p.area()));
        hero.paint_flight(p, r, radius, cover, art.backdrop(id));
        let shade = 1. - ramp(hero.detail / 0.6);
        if shade > 0. {
            p.fill_gradient(
                r,
                radius,
                &[
                    (0., Color::BLACK.alpha(0.04 * shade)),
                    (0.42, Color::BLACK.alpha(0.02 * shade)),
                    (1., rgb(0x050913).alpha(0.84 * shade)),
                ],
                false,
            );
        }
        p.unclip();
        p.layer(hero.detail, 0., || self.hero_shading(p));
    }
    pub fn paint_background(&self, p: &Canvas, art: &Artwork, motion: &crate::hero::Hero) {
        let Some(&id) = self.shown.get(self.selected) else {
            return;
        };
        let game = &self.games[id];
        let w = self.width;
        let h = self.height;
        let bg = INK;
        let full = p.area();
        p.fill(full, 0., bg);
        if let Some(frame) = motion.slide_frame() {
            let rect_image = rect(w * 0.17, 0., w * 0.83, h * 0.87);
            if let Some(soft) = art.backdrop(id) {
                p.image(soft, full, 0., 0.46 * (1. - frame.opacity));
            }
            if let Some(pic) = motion.slide_image() {
                let z = frame.zoom;
                let bounds = rect_image
                    .inset(-rect_image.w * z * 0.5, -rect_image.h * z * 0.5)
                    .offset(w * frame.x - rect_image.w * z * 0.3, 0.);
                // Extend the trailing side so the moving crop never exposes a hard edge.
                let overhang = (w - bounds.right()).max(0.);
                let bounds = bounds
                    .inset(-overhang * 0.5, -overhang * 0.32)
                    .offset(overhang * 0.5, 0.);
                p.image(pic, bounds, 0., frame.opacity);
                if bounds.x > w * 0.18 {
                    p.fill_gradient(
                        full,
                        0.,
                        &[
                            (bounds.x / w, INK),
                            ((bounds.x / w + 0.12).min(1.), INK.alpha(0.)),
                        ],
                        true,
                    );
                }
            } else if let Some(item) = self.games.get(frame.id) {
                let r = rect(w * (0.56 + frame.x), h * 0.16, w * 0.35, h * 0.45);
                if let Some(pic) = art.get(frame.id).filter(|_| art.is_icon(frame.id)) {
                    p.image_fit(pic, r, frame.opacity);
                } else {
                    center(
                        p,
                        &item.initials,
                        r,
                        96.,
                        700,
                        TEXT.alpha(0.65 * frame.opacity),
                    );
                }
            }
            self.hero_shading(p);
            return;
        }
        let key = crate::artwork::hero_key(id);
        let image = if art.get(key).is_some() { key } else { id };
        let hero = art.get(image);
        if let Some(pic) = hero.filter(|_| !art.is_icon(image)) {
            motion.paint(p, rect(w * 0.17, 0., w * 0.83, h * 0.87), Some(pic));
        } else {
            let tone = [0x393359, 0x214154, 0x4d3044, 0x263c55][id % 4];
            p.fill_gradient(full, 0., &[(0., bg), (1., rgb(tone))], true);
            if let Some(pic) = hero {
                p.image_fit(pic, rect(w * 0.56, h * 0.16, w * 0.35, h * 0.45), 1.);
            } else {
                center(
                    p,
                    &game.initials,
                    rect(w * 0.56, h * 0.16, w * 0.35, h * 0.45),
                    96.,
                    700,
                    TEXT.alpha(0.65),
                );
            }
            motion.paint(p, rect(w * 0.17, 0., w * 0.83, h * 0.87), None);
        }
        self.hero_shading(p);
    }
    fn hero_shading(&self, p: &Canvas) {
        let full = p.area();
        let bg = INK;
        p.fill_gradient(
            full,
            0.,
            &[
                (0., bg.alpha(0.68)),
                (0.25, bg.alpha(0.02)),
                (0.43, bg.alpha(0.06)),
                (0.79, bg),
                (1., bg),
            ],
            false,
        );
        p.fill_gradient(
            full,
            0.,
            &[
                (0., bg),
                (0.18, bg.alpha(0.97)),
                (0.36, bg.alpha(0.72)),
                (0.66, bg.alpha(0.04)),
                (1., bg.alpha(0.01)),
            ],
            true,
        );
    }

    pub fn paint_controls(&self, p: &Canvas, art: &Artwork, motion: &crate::hero::Hero) {
        let Some(&id) = self.shown.get(self.selected) else {
            return;
        };
        let (w, x) = (self.width, self.grid.x);
        if self.detail || motion.detail > 0. {
            let back = self.back_button();
            pill(p, back);
            p.icon(
                '\u{e72b}',
                rect(back.x + 12., back.y, 26., back.h),
                17.,
                TEXT,
            );
            label(
                p,
                "Back to library",
                rect(back.x + 45., back.y, 120., back.h),
                15.,
                600,
                TEXT,
            );
            for forward in [false, true] {
                let a = rect(
                    self.grid.right() - if forward { 44. } else { 100. },
                    32.,
                    44.,
                    44.,
                );
                pill(p, a);
                let available = if forward {
                    self.selected + 1 < self.shown.len()
                } else {
                    self.selected > 0
                };
                p.icon(
                    if forward { '\u{e76c}' } else { '\u{e76b}' },
                    a,
                    16.,
                    if available { TEXT } else { MUTED.alpha(0.45) },
                );
            }
        }
        let play = self.play_button();
        let size = (w * 0.06)
            .min(self.height * 0.09)
            .min((play.y - 131.) * 0.65)
            .clamp(30., 108.);
        let title = rect(x, play.y - size * 1.28 - 18., w * 0.5, size * 1.28);
        let draw_title = |id: usize| {
            let Some(game) = self.games.get(id) else {
                return;
            };
            let active = self.playing == Some(id);
            let status = if active && self.waiting && game.publisher_game().is_some() {
                self.launch_hint
                    .unwrap_or("Press Start in the official launcher")
            } else if active && self.waiting {
                "Launching…"
            } else if active {
                "Running"
            } else if game.installed.is_none() {
                "Checking…"
            } else if game.installed == Some(true) {
                "Installed"
            } else {
                "Missing"
            };
            let status = if active && !self.waiting {
                format!(
                    "{}   ·   Session {}",
                    match self.stop_state {
                        StopState::Closing | StopState::Quitting => "Stopping",
                        StopState::CanForce => "Check game",
                        _ => "Running",
                    },
                    session_time(self.session_ms)
                )
            } else {
                match &game.collection {
                    Some(name) if !name.is_empty() => format!("{status}   ·   {name}"),
                    _ => status.to_owned(),
                }
            };
            let color = match game.installed {
                Some(true) => LIME,
                Some(false) => PINK,
                None => rgb(0xc1c1d3),
            };
            p.circle(x + 4., title.y - 14., 4., color);
            label(
                p,
                &status,
                rect(x + 18., title.y - 26., w * 0.48, 24.),
                14.,
                600,
                TEXT,
            );
            if let Some(logo) = motion
                .slide_logo()
                .or_else(|| art.get(crate::artwork::logo_key(id)))
            {
                let width = (logo.w as f32 * title.h / logo.h as f32).min(w * 0.52);
                p.image_fit(logo, rect(x, title.y, width, title.h), 1.);
            } else {
                let width = p.measure(&game.title, size, 900);
                let size = size * (title.w / width.max(1.)).clamp(0.47, 1.);
                label(p, &game.title, title, size, 900, TEXT);
            }
        };
        let draw_actions = |id: usize| {
            let Some(game) = self.games.get(id) else {
                return;
            };
            let active = self.playing == Some(id);
            let busy = self.playing.is_some() && !active;
            let (idle, launching, running) = self.play_island.layers();
            let accent = rgb(0x9cf3c4);
            p.fill(play, 26., rgb(0x252438));
            if busy {
                center(p, "Game in use", play, 17., 700, TEXT);
            } else {
                let ink = rgb(0x15111b);
                p.fill(play, 26., LIME.alpha(idle));
                p.fill(play, 26., rgb(0x14372f).alpha(running));
                p.stroke(play, 26., 1., LIME.alpha(0.36 * (1. - idle)));
                if idle > 0. {
                    p.icon(
                        '\u{e768}',
                        rect(play.cx() - 40., play.y, 28., play.h),
                        17.,
                        ink.alpha(idle),
                    );
                    center(p, "Play", play.offset(14., 0.), 18., 750, ink.alpha(idle));
                }
                if launching > 0. {
                    p.icon(
                        '\u{e823}',
                        rect(play.x + 15., play.y, 30., play.h),
                        17.,
                        LIME.alpha(launching),
                    );
                    center(p, "Launching…", play, 17., 700, TEXT.alpha(launching));
                    if self.waiting {
                        p.icon(
                            '\u{e711}',
                            rect(play.right() - 42., play.y, 30., play.h),
                            13.,
                            TEXT.alpha(launching),
                        );
                    }
                }
                if running > 0. {
                    let t = self.stop_island.expansion().clamp(0., 1.);
                    let green = running * (1. - 2. * t).max(0.);
                    let red = running * (2. * t - 1.).max(0.);
                    p.fill(play, 26., rgb(0x492032).alpha(running * t));
                    p.circle(play.cx() - 43., play.cy(), 9., accent.alpha(0.14 * green));
                    p.circle(play.cx() - 43., play.cy(), 4., accent.alpha(green));
                    center(
                        p,
                        "Running",
                        play.offset(10., 0.),
                        17.,
                        700,
                        accent.alpha(green),
                    );
                    if red > 0. {
                        let caption = match self.stop_state {
                            StopState::Closing | StopState::Quitting => "Stopping…",
                            StopState::CanForce => "Force quit…",
                            _ => "Stop game",
                        };
                        p.fill(
                            rect(play.cx() - 60., play.cy() - 6., 12., 12.),
                            3.,
                            PINK.alpha(red),
                        );
                        center(p, caption, play.offset(10., 0.), 17., 700, PINK.alpha(red));
                    }
                }
            }
            let bounce = self.heart.amount;
            let heart = self.heart_button().inset(-2. * bounce, -2. * bounce);
            pill(p, heart);
            if bounce > 0. {
                p.fill(heart, heart.h / 2., PINK.alpha(0.14 * bounce));
            }
            p.icon(
                if game.favorite {
                    '\u{eb52}'
                } else {
                    '\u{e006}'
                },
                heart,
                23. + 5. * bounce,
                if game.favorite { PINK } else { TEXT },
            );
            let time = game
                .play_ms
                .saturating_add(if active { self.elapsed } else { 0 });
            let more = self.more_button();
            let panel = self.menu_panel(Menu::Game);
            if panel.is_none() {
                pill(p, more);
                p.icon('\u{e712}', more, 20., TEXT);
            }
            let left = panel.map_or(more.right(), |p| p.bounds.right()) + 76.;
            let visibility = ((self.grid.right() - left - 96.) / 44.).clamp(0., 1.);
            p.fill(
                rect(left - 54., play.y + 6., 1., 40.),
                0.,
                TEXT.alpha(0.22 * visibility),
            );
            p.icon(
                '\u{e823}',
                rect(left - 34., play.y, 25., 52.),
                18.,
                LIME.alpha(visibility),
            );
            label(
                p,
                "Total playtime",
                rect(left, play.y, 200., 24.),
                13.,
                500,
                MUTED.alpha(visibility),
            );
            label(
                p,
                &duration(time),
                rect(left, play.y + 23., 200., 32.),
                18.,
                700,
                TEXT.alpha(visibility),
            );
        };
        if let Some(frame) = motion.slide_frame() {
            p.offset_layer(frame.title, frame.x * 470., 0., || draw_title(frame.id));
            p.layer(frame.opacity, 0., || draw_actions(frame.id));
        } else {
            if let Some((old, alpha)) = motion.outgoing() {
                p.layer(alpha, -10. * (1. - alpha), || {
                    draw_title(old);
                    draw_actions(old);
                });
            }
            let reveal = motion.title();
            p.layer(reveal, 16. * (1. - reveal), || draw_title(id));
            let reveal = motion.actions();
            p.layer(reveal, 12. * (1. - reveal), || draw_actions(id));
        }
        if self.detail {
            if let Some(error) = self.error.as_deref().or(self
                .scan_status
                .as_deref()
                .filter(|s| s.contains("artwork")))
            {
                label(
                    p,
                    error,
                    rect(x, play.bottom() + 10., w - 2. * x, 32.),
                    15.,
                    600,
                    if self.error.is_some() { PINK } else { TEXT },
                );
            }
        }
    }
}
fn pill(p: &Canvas, r: Rect) {
    p.fill(r, r.h / 2., rgb(0x687083).alpha(0.24));
    p.stroke(r, r.h / 2., 1., TEXT.alpha(0.16));
}
fn session_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
fn duration(ms: u64) -> String {
    let minutes = ms / 60000;
    if ms == 0 {
        "0 min".into()
    } else if minutes == 0 {
        "< 1 min".into()
    } else if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{}h {}m", minutes / 60, minutes % 60)
    }
}
fn label(p: &Canvas, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
    p.text(s, r, size, weight, color, false)
}
fn center(p: &Canvas, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
    p.text(s, r, size, weight, color, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_clock_does_not_roll_over_at_checkpoints_or_midnight() {
        assert_eq!(session_time(59_999), "00:00:59");
        assert_eq!(session_time(60_000), "00:01:00");
        assert_eq!(session_time(90_061_000), "25:01:01");
    }
    #[test]
    fn filters_keep_hidden_and_removed_out_of_normal_views() {
        let games=(0..10).map(|i|Game::from_record(&serde_json::json!({"id":i.to_string(),"file":"demo.exe","title":format!("Test {i}"),"lastPlayed":i,"collection":format!("Group {i}"),"hidden":i>=8,"lumaRemoved":i==9})).unwrap()).collect();
        let mut v = View::new(games, 720., 430.);
        assert_eq!(v.shown.len(), 8);
        v.source = "Recent";
        v.filter();
        assert_eq!(v.shown, vec![7, 6, 5, 4, 3, 2, 1]);
        v.source = "Hidden";
        v.filter();
        assert_eq!(v.shown, vec![8]);
        assert_eq!(v.row_label(Menu::Game, 5), "Unhide game");
        v.source = "Removed";
        v.filter();
        assert_eq!(v.shown, vec![9]);
        assert_eq!(v.row_count(Menu::Game), 6);
        v.show_groups(0);
        assert_eq!(v.groups.len(), 8);
        assert_eq!(v.row_label(Menu::Source, 7), "Next collections   ›");
        v.show_groups(6);
        assert_eq!(v.row_label(Menu::Source, 1), "Group 6");
        v.group = Some("Group 6".into());
        v.source = "Collection";
        v.filter();
        assert_eq!(v.shown, vec![6]);
    }
    #[test]
    fn first_play_choice_has_no_clickable_heading() {
        let game =
            Game::from_record(&serde_json::json!({"id":"a","title":"A","file":"a.exe"})).unwrap();
        let mut v = View::new(vec![game], 690., 420.);
        v.open_more(Page::ChooseLaunch);
        v.sync_islands(false, std::time::Instant::now());
        let r = v.menu_rect(Menu::Game);
        assert_eq!(v.menu_item(r.cx(), r.y + 26.), None);
        for i in 1..=3 {
            assert_eq!(v.menu_item(r.cx(), r.y + 26. + 40. * i as f32), Some(i));
        }
        v.open_more(Page::Launch);
        assert_eq!(v.row_label(Menu::Game, 1), "Auto · Detect");
    }
    #[test]
    fn managed_launch_menu_keeps_auto_close_separate_from_auto_start() {
        let game = Game::from_record(&serde_json::json!({
            "id":"a","title":"Silver Palace","file":"SilverPalaceClient.exe","lumaAutoClose":false
        }))
        .unwrap();
        let mut v = View::new(vec![game], 690., 420.);
        v.open_more(Page::Launch);
        v.sync_islands(false, std::time::Instant::now());
        assert_eq!(v.row_count(Menu::Game), 7);
        assert_eq!(v.row_label(Menu::Game, 5), "Auto Start    On");
        assert_eq!(v.row_label(Menu::Game, 6), "Auto Close    Off");
        assert_eq!(v.launch_action(6), 7);
        let r = v.menu_rect(Menu::Game);
        assert!(r.y >= 0. && r.bottom() <= v.height);
        assert_eq!(
            v.menu_item(r.cx(), r.bottom() - 6. - v.row_height(Menu::Game) * 0.5),
            Some(6)
        );
    }
    #[test]
    fn portable_menu_and_more_submenus_match_hit_targets() {
        let game =
            Game::from_record(&serde_json::json!({"id":"a","title":"A","file":"a.exe"})).unwrap();
        let mut v = View::new(vec![game], 690., 420.);
        assert_eq!(v.row_count(Menu::Library), 6);
        for detail in [true, false] {
            v.detail = detail;
            for page in [
                Page::Main,
                Page::Artwork,
                Page::Launch,
                Page::Manage,
                Page::ArtTools,
                Page::ResetArt,
                Page::Uninstall,
            ] {
                v.open_more(page);
                v.sync_islands(false, std::time::Instant::now());
                let r = v.menu_rect(Menu::Game);
                assert!(r.y >= 0. && r.bottom() <= v.height && r.right() < v.width);
                for i in 0..v.row_count(Menu::Game) {
                    assert_eq!(v.menu_item(r.cx(), r.y + 26. + 40. * i as f32), Some(i));
                }
            }
        }
    }
    #[test]
    fn header_switches_share_a_clock_and_keep_search_usable() {
        let start = std::time::Instant::now();
        for width in [684., 940., 1280.] {
            let mut v = View::new(vec![], width, 480.);
            v.update_label = Some("Check for updates".into());
            v.focused = true;
            v.sync_islands(true, start);
            v.tick_islands(start + std::time::Duration::from_millis(320));
            assert!(v.header_controls().0.w > v.field.w);
            v.focused = false;
            for (i, menu) in [Menu::Add, Menu::Library, Menu::Add]
                .into_iter()
                .enumerate()
            {
                let now = start + std::time::Duration::from_millis(400 + i as u64 * 400);
                v.menu = Some(menu);
                v.sync_islands(true, now);
                for ms in (0..=320).step_by(8) {
                    v.tick_islands(now + std::time::Duration::from_millis(ms));
                    let (field, add) = v.header_controls();
                    assert!(field.w >= 78.99 && field.right() < add.x);
                }
                let bounds = v.menu_rect(menu);
                assert_eq!(v.menu_item(bounds.cx(), bounds.y + 26.), Some(0));
                assert_eq!(v.menu_item(bounds.cx(), bounds.y + 66.), Some(1));
                assert!(!v.moving());
            }
        }
    }
    #[test]
    fn settings_expansion_keeps_header_controls_separate() {
        let now = std::time::Instant::now();
        for width in [684., 730., 940., 1280.] {
            let mut v = View::new(vec![], width, 470.);
            v.island.sync(true, true, now);
            for ms in (10..=320).step_by(10) {
                v.island.tick(now + std::time::Duration::from_millis(ms));
                let (search, add) = v.header_controls();
                let panel = v.island.panel(v.scan, v.menu_rect(Menu::Library)).unwrap();
                assert!(search.x > v.favorite.right() && search.w >= 79.);
                assert!(search.right() < add.x && add.right() < panel.bounds.x);
            }
        }
    }

    #[test]
    fn library_menu_hits_only_visible_rows_and_resets_on_resize() {
        use std::time::{Duration, Instant};
        let mut v = View::new(vec![], 1280., 800.);
        let now = Instant::now();
        v.update_label = Some("Check for updates".into());
        let menu = v.menu_rect(Menu::Library);
        v.menu = Some(Menu::Library);
        v.island.sync(true, true, now);
        assert_eq!(v.menu_item(menu.cx(), menu.y + 26.), None);
        v.island.tick(now + Duration::from_millis(320));
        assert_eq!(v.menu_item(menu.cx(), menu.y + 26.), Some(0));
        assert_eq!(v.menu_item(menu.cx(), menu.y + 66.), Some(1));
        assert_eq!(v.menu_item(menu.cx(), menu.y + 106.), Some(2));
        assert_eq!(v.menu_item(menu.cx(), menu.y + 130.), Some(3));
        assert_eq!(v.menu_item(menu.cx(), menu.y + 249.), None);
        v.resize(730., 470.);
        assert!(v.menu.is_none());
        assert!(v.island.panel(v.scan, v.menu_rect(Menu::Library)).is_none());
    }
    #[test]
    fn header_controls_fit_at_minimum_width_and_dpi() {
        let mut view = View::new(vec![], 1280., 800.);
        for scale in [1., 1.25, 1.5, 2.] {
            for width in [700., 730., 800., 900., 1280.] {
                view.resize(width - 16. / scale, 470.);
                assert!(view.library.right() < view.favorite.x);
                assert!(view.favorite.right() < view.field.x);
                assert!(view.field.right() < view.add.x);
                assert!(view.add.right() < view.scan.x);
            }
        }
    }
    #[test]
    fn more_tracks_play_and_only_accepts_visible_actions() {
        let game =
            Game::from_record(&serde_json::json!({"id":"a","title":"Demo","file":"test.exe"}))
                .unwrap();
        let mut v = View::new(vec![game], 714., 430.);
        let now = std::time::Instant::now();
        v.menu = Some(Menu::Game);
        v.playing = Some(0);
        v.waiting = true;
        v.sync_islands(true, now);
        let r = v.menu_rect(Menu::Game);
        assert_eq!(v.menu_item(r.cx(), r.cy()), None);
        for ms in (10..=320).step_by(10) {
            let t = now + std::time::Duration::from_millis(ms);
            v.sync_islands(true, t);
            v.tick_islands(t);
            let panel = v.menu_panel(Menu::Game).unwrap();
            assert_eq!(panel.bounds.x, v.more_button().x);
            assert!(panel.bounds.right() < v.grid.right());
        }
        let r = v.menu_rect(Menu::Game);
        for i in 0..v.row_count(Menu::Game) {
            assert_eq!(v.menu_item(r.cx(), r.y + 26. + 40. * i as f32), Some(i));
        }
        v.menu = None;
        v.sync_islands(false, now);
        assert!(v.menu_panel(Menu::Game).is_none());
    }
    #[test]
    fn filter_is_anchored_above_the_row_and_below_the_grid() {
        let mut v = View::new(vec![], 714., 430.);
        let now = std::time::Instant::now();
        for all in [false, true] {
            v.show_all(all);
            v.menu = Some(Menu::Source);
            let rows = v.menu_rect(Menu::Source);
            let button = v.source_button();
            assert!(rows.y >= 0. && rows.bottom() < v.height);
            assert_eq!(rows.y > button.bottom(), all);
            v.sync_islands(true, now);
            assert_eq!(v.menu_item(rows.cx(), rows.y + 26.), None);
            v.tick_islands(now + std::time::Duration::from_millis(320));
            let panel = v.menu_panel(Menu::Source).unwrap();
            assert!(panel.bounds.contains(button.cx(), button.cy()));
            for i in 0..v.row_count(Menu::Source) {
                assert_eq!(
                    v.menu_item(
                        rows.cx(),
                        rows.y + 6. + v.row_height(Menu::Source) * (i as f32 + 0.5)
                    ),
                    Some(i)
                );
            }
        }
    }
    #[test]
    fn visible_cards_stagger_and_finish_together_on_large_displays() {
        let mut layout = LayoutMotion {
            phase: 0.35,
            ..Default::default()
        };
        assert!(layout.reveal(0) > layout.reveal(1));
        assert_eq!(layout.reveal(8), 0.);
        layout.grid = vec![(0, Rect::default()); 101];
        layout.phase = 0.7;
        assert!(layout.reveal(99) > layout.reveal(100));
        layout.phase = 1.;
        assert_eq!(layout.reveal(100), 1.);
    }
    #[test]
    fn layout_reversal_keeps_selection_and_visible_position() {
        let games = (0..100)
            .map(|id| {
                Game::from_record(
                    &serde_json::json!({"id":id.to_string(),"title":"Demo","file":"test.exe"}),
                )
                .unwrap()
            })
            .collect();
        let mut v = View::new(games, 1280., 720.);
        v.move_by(45);
        let now = std::time::Instant::now();
        let row = v.viewport();
        v.toggle_layout(true, now);
        assert_eq!(v.viewport(), row);
        assert!(v.range().contains(&45));
        let middle = now + std::time::Duration::from_millis(125);
        v.tick_islands(middle);
        let mid = v.viewport();
        assert!(mid.y > GRID_TOP && mid.y < row.y);
        v.toggle_layout(true, middle);
        assert_eq!(v.viewport(), mid);
        v.tick_islands(middle + std::time::Duration::from_millis(350));
        assert_eq!(v.viewport(), row);
        assert_eq!(v.selected, 45);
        v.toggle_layout(false, middle);
        assert!(!v.switching());
        assert_eq!(v.viewport().y, GRID_TOP);
        v.toggle_layout(true, middle);
        v.resize(800., 480.);
        assert!(!v.switching());
    }
    #[test]
    fn library_and_grid_keep_independent_scroll_positions() {
        let games = (0..100)
            .map(|i| {
                Game::from_record(
                    &serde_json::json!({"id":i.to_string(),"title":"Test","file":"a.exe"}),
                )
                .unwrap()
            })
            .collect();
        let mut v = View::new(games, 1280., 720.);
        let now = std::time::Instant::now();
        v.move_by(9);
        let row = v.range();
        v.toggle_layout(false, now);
        v.scroll_to(1450.5);
        let grid = v.range();
        v.selected = grid.start;
        v.toggle_layout(false, now);
        assert_eq!(v.range(), row);
        assert_eq!(v.selected, 9);
        v.toggle_layout(true, now);
        assert_eq!(v.range(), grid);
        assert_eq!(v.scroll, 1450.5);
        v.filter();
        assert_eq!(v.scroll, 0.);
        assert!(v.grid_scroll.is_none());
    }
    fn card_view() -> View {
        let games = (0..20)
            .map(|i| {
                Game::from_record(
                    &serde_json::json!({"id":i.to_string(),"title":"Test","file":"a.exe"}),
                )
                .unwrap()
            })
            .collect();
        View::new(games, 1280., 720.)
    }
    #[test]
    fn returning_to_a_partially_clipped_cover_keeps_the_scroll_offset() {
        let mut v = card_view();
        v.show_all(true);
        v.scroll_to(58.25);
        let index = v.range().start + 1;
        let r = v.cover(index);
        assert!(r.y < v.grid.y);
        v.open_detail(index);
        v.back();
        assert_eq!(v.scroll, 58.25);
        assert_eq!(v.cover(index), r);
    }
    #[test]
    fn hover_lifts_both_layouts_and_stops_on_leave() {
        let mut v = card_view();
        let now = std::time::Instant::now();
        for all in [false, true] {
            v.show_all(all);
            let original = v.cover(1);
            v.pointer_move(original.cx(), original.cy());
            v.update_cards(true, now);
            assert!(v.moving());
            v.update_cards(true, now + std::time::Duration::from_secs(1));
            let raised = v.cover(1);
            assert!(raised.w > original.w && raised.cy() < original.cy());
            assert_eq!(v.hit(raised.x + 1., raised.cy()), Some(1));
            assert!(!v.moving());
            v.clear_pointer();
            v.update_cards(true, now + std::time::Duration::from_secs(2));
            assert_eq!(v.cover(1), original);
            assert!(!v.moving());
            v.pointer_move(original.cx(), original.cy());
            v.update_cards(false, now);
            assert_eq!(v.cover(1), original);
        }
    }
    #[test]
    fn carousel_accumulates_wheel_input_and_reverses_without_changing_hero() {
        let mut v = card_view();
        let now = std::time::Instant::now();
        let at = |ms| now + std::time::Duration::from_millis(ms);
        v.wheel_row(60., true, now);
        assert!(!v.moving());
        v.wheel_row(60., true, now);
        v.update_cards(true, at(90));
        let x = v.row_position();
        assert!(x > 0. && x < 1.);
        assert_eq!(v.range(), 0..4);
        v.wheel_row(-120., true, at(90));
        assert_eq!(v.row_position(), x);
        v.update_cards(true, at(160));
        assert!(v.row_position() < x);
        v.update_cards(true, at(900));
        assert!(!v.moving());
        v.wheel_row(24000., false, at(950));
        assert_eq!(v.range(), 17..20);
        assert_eq!(v.selected, 0);
        v.toggle_layout(false, at(1000));
        v.toggle_layout(false, at(1100));
        assert_eq!(v.range(), 17..20);
    }
    #[test]
    fn carousel_tracks_selection_across_resize_and_grid_switches() {
        let games = (0..8)
            .map(|id| {
                Game::from_record(
                    &serde_json::json!({"id":id.to_string(),"title":"Demo","file":"test.exe"}),
                )
                .unwrap()
            })
            .collect();
        let mut v = View::new(games, 1440., 900.);
        assert_eq!(v.range(), 0..3);
        v.move_by(4);
        assert_eq!(v.range(), 2..5);
        assert_eq!(v.hit(v.slot(4).cx(), v.slot(4).cy()), Some(4));
        v.resize(730., 470.);
        assert_eq!(v.range(), 3..5);
        assert!(v.play_button().bottom() < v.source_button().y);
        v.show_all(true);
        assert!(v.range().contains(&4));
        v.show_all(false);
        assert_eq!(v.selected, 4);
        assert!(v.range().contains(&4));
        v.source = "Steam";
        v.filter();
        assert!(v.range().is_empty());
        assert!(v.outline().is_none());
    }
    #[test]
    fn scanning_after_unfavoriting_last_game_returns_to_grid() {
        let game = Game::from_record(
            &serde_json::json!({"id":"a","title":"A","file":"a.exe","favorite":true}),
        )
        .unwrap();
        let mut view = View::new(vec![game], 1280., 800.);
        view.favorites = true;
        view.filter();
        view.open_detail(0);
        view.refresh_after_scan();
        assert!(view.detail);
        view.games[0].favorite = false;
        view.games.push(
            Game::from_record(&serde_json::json!({"id":"b","title":"B","file":"b.exe"})).unwrap(),
        );
        view.refresh_after_scan();
        assert!(!view.detail && view.shown.is_empty());
        view.back();
        view.open_detail(0);
        assert!(!view.detail);
    }
    #[test]
    fn viewport_tracks_only_intersecting_cards() {
        let mut view = View::new(vec![], 1280., 800.);
        view.show_all(true);
        view.shown = (0..1000).collect();
        assert_eq!(view.range(), 0..view.columns * 3);
        view.scroll_to(view.card.h);
        assert_eq!(view.range().start, view.columns);
        view.scroll_to(f32::MAX);
        assert_eq!(view.range().end, 1000);
        assert!(view.range().len() <= 20);
        view.selected = 999;
        view.resize(850., 600.);
        assert!(view.range().contains(&999));
        assert!(view.outline().is_some());
        view.filter();
        assert!(view.range().is_empty());
        assert_eq!(view.scroll, 0.);
    }
}
