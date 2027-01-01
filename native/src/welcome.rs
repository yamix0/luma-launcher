//! First-run guide. Only an explicit Finish commits the draft preferences.
use crate::{
    artwork::Artwork,
    island::Island,
    profile::Profile,
    render::{rect, rgb, Canvas, Rect},
    view::View,
};
use std::time::Instant;

#[derive(Default, Clone, Copy)]
pub struct Draft {
    pub first: bool,
    pub grid: bool,
    pub motion: bool,
    pub fullscreen: bool,
    pub online: bool,
    pub watch: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Step {
    #[default]
    Intro,
    Style,
    Scan,
    Art,
    Done,
}
use Step::*;
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Action {
    #[default]
    Next,
    Back,
    Skip,
    Hero,
    Grid,
    Motion,
    Fullscreen,
    Source(usize),
    Folder,
    Watch,
    Later,
    Online,
    Key,
    Link,
}

#[derive(Default)]
pub struct Guide {
    pub open: bool,
    pub step: Step,
    pub draft: Draft,
    pub focus: Action,
    pub sources: [bool; 4],
    pub added: usize,
    pub status: String,
    pub pointer: Option<(f32, f32)>,
    pub saving: bool,
    island: Island,
    preview: Island,
    reveal: Option<Instant>,
    transition: Option<Instant>,
    progress: f32,
    from: f32,
    pub tips: u8,
    pub tip: Option<usize>,
    tip_island: Island,
    tip_last: usize,
}
fn height(step: Step) -> f32 {
    match step {
        Intro => 344.,
        Done => 334.,
        Style => 420.,
        Scan => 426.,
        Art => 418.,
    }
}
fn smooth(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}
impl Guide {
    pub fn start(&mut self, p: &Profile, first: bool) {
        *self = Self {
            open: true,
            draft: Draft {
                first,
                grid: p.grid,
                motion: p.motion,
                fullscreen: p.fullscreen,
                online: p.online,
                watch: false,
            },
            sources: [true; 4],
            tips: p.tips,
            from: height(Intro),
            transition: Some(Instant::now()),
            ..Default::default()
        };
    }
    pub fn go(&mut self, step: Step) {
        self.from = self.height();
        self.step = step;
        self.transition = Some(Instant::now());
        self.progress = 0.;
        self.focus = Action::Next;
        self.pointer = None;
        self.status.clear();
    }
    pub fn advance(&mut self, back: bool) {
        self.go(match (self.step, back) {
            (Intro, false) | (Scan, true) => Style,
            (Style, false) | (Art, true) => Scan,
            (Scan, false) | (Done, true) => Art,
            (Art, false) | (Done, false) => Done,
            _ => Intro,
        });
    }
    pub fn finish(&mut self) {
        self.saving = false;
        self.open = false;
        self.reveal = self.draft.motion.then(Instant::now);
    }
    pub fn card_progress(&self, rank: usize) -> f32 {
        self.reveal.map_or(1., |start| {
            smooth((start.elapsed().as_secs_f32() - 0.09 - rank.min(6) as f32 * 0.034) / 0.27)
        })
    }
    pub fn moving(&self) -> bool {
        self.reveal.is_some()
            || self.preview.active()
            || self.transition.is_some()
            || self.island.active()
            || self.tip_island.active()
    }
    pub fn blocks(&self) -> bool {
        self.open || self.island.active()
    }
    pub fn tick(&mut self, now: Instant, motion: bool) {
        let animate = motion && self.draft.motion;
        if self.reveal.is_some_and(|start| {
            !animate || now.saturating_duration_since(start).as_secs_f32() >= 0.58
        }) {
            self.reveal = None
        }
        self.preview.sync(
            self.draft.grid,
            animate && self.open && self.step == Style,
            now,
        );
        self.preview.tick(now);
        self.island.sync(self.open, animate, now);
        self.island.tick(now);
        self.tip_island.sync(self.tip.is_some(), motion, now);
        self.tip_island.tick(now);
        if let Some(start) = self.transition {
            let d = if self.step == Intro { 0.64 } else { 0.29 };
            self.progress = if self.open && animate {
                (now.saturating_duration_since(start).as_secs_f32() / d).min(1.)
            } else {
                1.
            };
            if self.progress >= 1. {
                self.transition = None
            }
        }
    }
    fn height(&self) -> f32 {
        self.from + (height(self.step) - self.from) * smooth(self.progress)
    }
    fn bounds(&self, w: f32, h: f32) -> Rect {
        let width = (w - 24.).clamp(300., 524.);
        let height = self.height().min((h - 16.).max(320.));
        rect((w - width) * 0.5, (h - height) * 0.5, width, height)
    }
    // A shared layout drives painting, pointer hits and keyboard focus.
    fn controls(&self, r: Rect) -> Vec<(Action, Rect, &'static str)> {
        use Action::*;
        let mut items = Vec::with_capacity(11);
        let left = r.x + 30.;
        let width = r.w - 60.;
        let half = (width - 12.) / 2.;
        let foot = r.bottom() - 65.;
        let y = r.y + 114.;
        let unit = (foot - y - 18.) / 4.;
        let cell = |i: usize| {
            rect(
                left + (i % 2) as f32 * (half + 12.),
                y + (i / 2) as f32 * unit,
                half,
                unit - 6.,
            )
        };
        let row = |i: f32| rect(left, y + unit * i, width, unit - 5.);
        let next = match self.step {
            Intro => "Get started",
            Scan => "Scan games",
            Done => "Explore my library",
            _ => "Continue",
        };
        let button = if matches!(self.step, Intro | Done) {
            rect(r.cx() - 109., foot, 218., 42.)
        } else {
            rect(r.right() - 194., foot, 164., 42.)
        };
        items.push((Next, button, next));
        match self.step {
            Style => {
                for (i, (action, label)) in [(Hero, "Hero"), (Grid, "Grid")].into_iter().enumerate()
                {
                    let mut a = cell(i);
                    a.h = 2. * unit - 8.;
                    items.push((action, a, label));
                }
                items.push((Motion, row(2.), "Motion effects"));
                items.push((Fullscreen, row(3.), "Start in fullscreen"));
            }
            Scan => {
                for (i, label) in ["Steam", "Epic Games", "Installed games", "Shortcuts"]
                    .into_iter()
                    .enumerate()
                {
                    items.push((Source(i), cell(i), label));
                }
                items.push((Folder, row(2.), "Deep scan selected folders or drives…"));
                if self.draft.first {
                    items.push((Watch, row(3.), "Watch for new games after setup"));
                }
                items.push((Later, rect(r.cx() - 100., foot, 148., 42.), "Not now"));
            }
            Art => {
                items.push((Online, row(1.9), "Automatic artwork"));
                let mut key = cell(0);
                key.y = y + 3. * unit;
                items.push((Key, key, "SteamGridDB key…"));
                items.push((Link, key.offset(half + 12., 0.), "Get a free key  ↗"));
            }
            _ => {}
        }
        if self.step != Intro {
            items.push((Back, rect(left, foot, 76., 42.), "Back"));
        }
        {
            items.push((
                Skip,
                rect(r.right() - 122., r.y + 12., 104., 30.),
                "Skip setup",
            ))
        }
        items
    }
    pub fn cycle(&mut self, reverse: bool) {
        let buttons = self.controls(self.bounds(800., 600.));
        let i = buttons
            .iter()
            .position(|a| a.0 == self.focus)
            .unwrap_or_default();
        self.focus = buttons[(i + if reverse { buttons.len() - 1 } else { 1 }) % buttons.len()].0;
        self.pointer = None;
    }
    pub fn hit(&self, w: f32, h: f32, x: f32, y: f32) -> Option<Action> {
        self.controls(self.bounds(w, h))
            .into_iter()
            .find(|(_, b, _)| b.contains(x, y))
            .map(|a| a.0)
    }
    pub fn hover_tip(&mut self, index: usize) {
        if self.tips & (1 << index) != 0 {
            self.tip = Some(index);
            self.tip_last = index;
        }
    }
    pub fn dismiss_hit(&self, w: f32, h: f32, x: f32, y: f32) -> Option<u8> {
        let i = self.tip?;
        let b = tip_bounds(w, h);
        if !b.contains(x, y) {
            return None;
        }
        Some(if x > b.right() - 114. {
            63
        } else if x > b.right() - 187. {
            1 << i
        } else {
            0
        })
    }
    pub fn paint_tip(&self, p: &Canvas) {
        let area = p.area();
        let b = tip_bounds(area.w, area.h);
        let Some(panel) = self
            .tip_island
            .morph(rect(b.cx() - 30., b.cy() - 18., 60., 36.), b)
        else {
            return;
        };
        p.fill(panel.bounds, 22., rgb(0x292635).alpha(panel.opacity));
        p.stroke(
            panel.bounds,
            22.,
            1.,
            rgb(0xddd5ff).alpha(0.25 * panel.opacity),
        );
        let text = [
            "Search your library with Ctrl + F.",
            "Add an EXE or deep scan a folder.",
            "Press F10 to open Settings.",
            "Manage paths, artwork and launch options.",
            "Play a game to track your time.",
            "View all games in a grid.",
        ][self.tip_last];
        p.layer(panel.rows, 0., || {
            p.text(
                text,
                rect(b.x + 18., b.y, b.w - 206., b.h),
                13.,
                550,
                rgb(0xffffff),
                false,
            );
            p.text(
                "Got it",
                rect(b.right() - 187., b.y, 73., b.h),
                13.,
                700,
                rgb(0xe1d5ff),
                true,
            );
            p.text(
                "Dismiss all",
                rect(b.right() - 114., b.y, 110., b.h),
                13.,
                500,
                rgb(0xc5c0d0),
                true,
            );
        });
    }
}
fn tip_bounds(w: f32, h: f32) -> Rect {
    let width = 532f32.min(w - 24.);
    rect((w - width) * 0.5, h - 65., width, 46.)
}

fn landscape(p: &Canvas, b: Rect, theme: usize) {
    let (sky, haze, ink) = [
        (0x614586, 0xffaa94, 0x241e42),
        (0x215877, 0x82d6dc, 0x11253a),
        (0x373360, 0xb8a3ff, 0x221e37),
    ][theme % 3];
    p.fill_gradient(
        b,
        9.,
        &[(0., rgb(sky)), (0.75, rgb(haze)), (1., rgb(ink))],
        false,
    );
    let rad = b.h.min(b.w) * 0.16;
    p.circle(b.x + b.w * 0.67, b.y + b.h * 0.37, rad, rgb(0xffedd8));
    p.clip(b.inset(1., 1.));
    for (x, y, r) in [(0.12, 1.35, 0.88), (0.52, 1.57, 0.89), (0.95, 1.46, 0.94)] {
        p.circle(b.x + b.w * x, b.y + b.h * y, b.h * r, rgb(ink));
    }
    p.unclip();
}

impl Guide {
    pub fn paint(&self, p: &Canvas, v: &View, art: &Artwork) {
        use Action::*;
        let r = self.bounds(v.width, v.height);
        let Some(panel) = self
            .island
            .morph(rect(r.cx() - 44., r.cy() - 28., 88., 56.), r)
        else {
            return;
        };
        let a = panel.opacity;
        let t = self.progress;
        let id = v.shown.get(v.selected).copied();
        let photo = id.and_then(|i| art.backdrop(i).or_else(|| art.get(i)));
        let screen = p.area();
        p.fill_gradient(
            screen,
            0.,
            &[
                (0., rgb(0x151321).alpha(a)),
                (0.54, rgb(0x302841).alpha(a)),
                (1., rgb(0x101522).alpha(a)),
            ],
            true,
        );
        if let Some(image) = photo {
            p.image(image, screen.inset(-12. * t, -12. * t), 0., 0.38 * a);
        } else {
            // A quiet field of orbit lines and stars, even before a library exists.
            for i in 0..9 {
                let d = (i as f32 + 1.) * 33. + 18. * smooth(t);
                p.stroke(
                    screen.inset(-d, screen.h * 0.29 - d),
                    screen.h,
                    1.,
                    rgb(0xd3beff).alpha(0.085 * a),
                );
            }
            for i in 0..56 {
                p.circle(
                    screen.w * ((i * 79 % 127) as f32 / 127.),
                    screen.h * ((i * 43 % 89) as f32 / 89.),
                    if i % 7 == 0 { 1.55 } else { 0.8 },
                    rgb(0xffdfef).alpha(a * 0.52),
                );
            }
        }
        p.fill_gradient(
            screen,
            0.,
            &[
                (0., rgb(0x090b12).alpha(0.14 * a)),
                (1., rgb(0x090a12).alpha(0.75 * a)),
            ],
            false,
        );
        if self.step == Style {
            let grid = self.preview.expansion().clamp(0., 1.);
            let cols = ((screen.w / 210.).round() as usize).clamp(4, 10);
            let gap = 15.;
            let width = (screen.w - gap * (cols as f32 + 1.)) / cols as f32;
            let rows = (screen.h / (width * 0.51 + gap)).ceil() as usize;
            p.layer(panel.rows * smooth(t) * 0.4, 0., || {
                for j in 0..rows * cols {
                    let col = j % cols;
                    let row = j / cols;
                    let opacity = if row == 0 { 1. } else { grid };
                    if opacity == 0. {
                        continue;
                    }
                    let y = gap
                        + row as f32 * (width * 0.51 + gap)
                        + (1. - grid) * (screen.h - width * 0.51 - gap * 2.);
                    let tile = rect(gap + col as f32 * (width + gap), y, width, width * 0.51);
                    if let Some(image) = v.shown.get(j).and_then(|i| art.get(*i)) {
                        p.image(image, tile, 12., opacity);
                    } else {
                        p.layer(opacity, 0., || landscape(p, tile, j));
                    }
                }
            });
        }
        let b = panel.bounds;
        p.fill(b.offset(0., 12.), 28., rgb(0x05040b).alpha(0.26 * a));
        p.fill_gradient(
            b,
            28.,
            &[
                (0., rgb(0x292638).alpha(0.98 * a)),
                (1., rgb(0x151620).alpha(0.99 * a)),
            ],
            false,
        );
        p.stroke(b, 28., 1., rgb(0xf2e9ff).alpha(0.19 * a));
        let fg = rgb(0xfbf9ff);
        let sub = rgb(0xc0bbce);
        let lilac = rgb(0xe4d8ff);
        let step = self.step as usize;
        p.layer(panel.rows, 0., || {
            for i in 0..5 {
                p.fill(
                    rect(r.cx() - 49. + i as f32 * 21., r.y + 25., 14., 4.),
                    2.,
                    if i <= step { lilac } else { rgb(0x514c61) },
                );
            }
        });
        let (title, desc) = match self.step {
            Intro => (
                "Welcome to Luma",
                "Launch your games, collect artwork and track playtime.",
            ),
            Style => (
                "Make it yours",
                "Choose your library layout and how it moves.",
            ),
            Scan => (
                "Find your games",
                "Choose sources for this scan. Review every match before adding.",
            ),
            Art => (
                "Bring your library to life",
                "Use built-in sources first. SteamGridDB is optional.",
            ),
            Done => (
                "You’re all set",
                if v.games.is_empty() {
                    "Use Add game to start your collection."
                } else {
                    "Your games are ready to explore."
                },
            ),
        };
        let large = matches!(self.step, Intro | Done);
        let line = |s: &str, y: f32, size: f32, weight, c| {
            p.text(
                s,
                rect(r.x + 12., y, r.w - 24., size + 13.),
                size,
                weight,
                c,
                true,
            )
        };
        let y = if large { r.cy() - 42. } else { r.y + 39. };
        let alpha = panel.rows * smooth(t * 2.);
        if large {
            let size = 48. + 10. * smooth(t);
            if self.step == Intro {
                p.brand(
                    rect(r.cx() - size / 2., y - 67., size, size * 0.77),
                    rgb(0xffd9d0).alpha(alpha),
                );
            } else {
                p.icon(
                    '\u{e73e}',
                    rect(r.cx() - 28., y - 72., 56., 57.),
                    38.,
                    lilac.alpha(alpha),
                );
            }
        }
        p.layer(alpha, (1. - smooth(t)) * 9., || {
            line(title, y, if large { 32. } else { 26. }, 750, fg);
            line(desc, y + if large { 49. } else { 39. }, 14., 450, sub);
            if self.step == Done {
                line(
                    &format!(
                        "{} added   ·   {} in library   ·   Artwork {}",
                        self.added,
                        v.games.len(),
                        if self.draft.online { "on" } else { "off" }
                    ),
                    y + 87.,
                    14.,
                    600,
                    lilac,
                );
            }
            if self.step == Intro {
                line(
                    "One library   /   Steam, Epic and local games",
                    y + 85.,
                    13.,
                    600,
                    lilac,
                );
            }
            if self.step == Art {
                let h = (r.h - 197.) * 0.42;
                let b = rect(r.cx() - 86., r.y + 111., 172., h);
                let first = b.offset(-99., 0.);
                let last = b.offset(99., 0.);
                p.fill(first, 10., rgb(0x373244));
                p.text(
                    id.map_or("A", |i| v.games[i].initials.as_str()),
                    first,
                    26.,
                    750,
                    sub,
                    true,
                );
                p.icon(
                    '\u{e72a}',
                    rect(r.cx() - 10., first.cy() - 10., 20., 20.),
                    15.,
                    sub,
                );
                p.layer(smooth((t - 0.25) / 0.75), 0., || {
                    if let Some(img) = id.and_then(|i| art.get(i)) {
                        p.image(img, last, 10., smooth(t));
                    } else {
                        landscape(p, last, 0);
                    }
                });
                if let Some(i) = id {
                    p.fill(last, 10., rgb(0x080718).alpha(0.49));
                    p.text(&v.games[i].title, last.inset(7., 0.), 14., 700, fg, true);
                }
            }
        });
        for (i, (key, area, label)) in self.controls(r).into_iter().enumerate() {
            let active = match key {
                Hero => !self.draft.grid,
                Grid => self.draft.grid,
                Motion => self.draft.motion,
                Fullscreen => self.draft.fullscreen,
                Source(n) => self.sources[n],
                Watch => self.draft.watch,
                Online => self.draft.online,
                _ => false,
            };
            let hot = self
                .pointer
                .map_or(self.focus == key, |(x, y)| area.contains(x, y));
            let reveal = if key == Skip {
                1.
            } else {
                smooth(t * 1.65 - i as f32 * 0.055)
            };
            p.layer(panel.rows * reveal, (1. - reveal) * 6., || {
                let pill = matches!(key, Next | Skip | Back | Later);
                let rad = if pill { 22. } else { 12. };
                if key == Next {
                    p.fill(area, rad, if hot { rgb(0xf2eaff) } else { lilac });
                } else if !pill || hot {
                    p.fill(
                        area,
                        rad,
                        if active { rgb(0x423955) } else { rgb(0x2d2c3a) },
                    );
                }
                if hot || active {
                    p.stroke(area, rad, 1.5, lilac.alpha(if hot { 1. } else { 0.55 }));
                }
                let label = if key == Next && self.saving {
                    "Saving…"
                } else {
                    label
                };
                match key {
                    Hero | Grid => {
                        let zone = area.inset(10., 8.);
                        let h = area.h - 36.;
                        if key == Grid {
                            for j in 0..6 {
                                let w = (zone.w - 8.) / 3.;
                                landscape(
                                    p,
                                    rect(
                                        zone.x + (j % 3) as f32 * (w + 4.),
                                        zone.y + (j / 3) as f32 * (h + 4.) / 2.,
                                        w,
                                        (h - 4.) / 2.,
                                    ),
                                    j,
                                );
                            }
                        } else {
                            landscape(p, rect(zone.x, zone.y, zone.w, h), 0);
                            p.fill(rect(zone.x + 12., zone.y + h * 0.57, 38., 9.), 5., fg);
                        }
                        p.text(
                            label,
                            rect(area.x, area.bottom() - 27., area.w, 24.),
                            14.,
                            650,
                            fg,
                            true,
                        );
                    }
                    Motion | Fullscreen | Watch | Online | Source(_) => {
                        p.text(label, area.inset(14., 0.), 14., 550, fg, false);
                        let sw = rect(area.right() - 47., area.cy() - 10., 34., 20.);
                        p.fill(sw, 10., if active { lilac } else { rgb(0x565464) });
                        p.circle(
                            sw.x + if active { 24. } else { 10. },
                            sw.cy(),
                            7.,
                            if active { rgb(0x2d233d) } else { fg },
                        );
                    }
                    _ => p.text(
                        label,
                        area,
                        if key == Skip { 13. } else { 14. },
                        600,
                        if key == Next { rgb(0x181424) } else { fg },
                        true,
                    ),
                }
            });
        }
        let note = v.error.as_deref().unwrap_or(&self.status);
        if !note.is_empty() {
            p.text(
                note,
                rect(r.x + 18., r.bottom() - 89., r.w - 36., 20.),
                12.,
                550,
                if v.error.is_some() {
                    rgb(0xffaaaa)
                } else {
                    lilac
                },
                true,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_step_can_skip_and_all_buttons_have_distinct_hits() {
        let mut g = Guide::default();
        g.draft.first = true;
        for step in [Intro, Style, Scan, Art, Done] {
            g.go(step);
            g.tick(Instant::now(), false);
            assert!(!g.moving());
            for (w, h) in [(684., 414.), (1280., 720.), (1920., 1080.)] {
                let actions = g.controls(g.bounds(w, h));
                assert!(actions.iter().any(|b| b.0 == Action::Skip));
                for (a, b, _) in actions {
                    assert_eq!(g.hit(w, h, b.cx(), b.cy()), Some(a));
                    assert!(b.x >= 0. && b.right() <= w && b.y >= 0. && b.bottom() <= h);
                }
            }
        }
    }
    #[test]
    fn back_keeps_the_draft_and_animation_stops() {
        let mut g = Guide {
            open: true,
            ..Default::default()
        };
        g.draft.motion = true;
        g.advance(false);
        g.draft.grid = true;
        g.advance(false);
        assert_eq!(g.step, Scan);
        g.advance(true);
        assert_eq!(g.step, Style);
        assert!(g.draft.grid);
        let now = Instant::now();
        g.tick(now, true);
        assert!(g.moving());
        g.tick(now + std::time::Duration::from_secs(1), true);
        assert!(!g.moving());
        g.open = false;
        g.tick(now, false);
        assert!(!g.blocks());
    }
    #[test]
    fn disabled_tips_cannot_be_reopened_by_hover() {
        let mut g = Guide {
            tips: 1,
            ..Default::default()
        };
        g.hover_tip(1);
        assert!(g.tip.is_none());
        g.hover_tip(0);
        let b = tip_bounds(1280., 720.);
        assert_eq!(
            g.dismiss_hit(1280., 720., b.right() - 145., b.cy()),
            Some(1)
        );
        assert_eq!(
            g.dismiss_hit(1280., 720., b.right() - 50., b.cy()),
            Some(63)
        );
    }
}
