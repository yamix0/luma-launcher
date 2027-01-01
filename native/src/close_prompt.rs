use crate::{
    island::Island,
    render::{rect, rgb, Canvas, Rect},
};
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Cancel,
    Exit,
    Tray,
    Force,
    Notes,
    Update,
    Restart,
    Later,
}
const BUTTONS: [(Choice, &str); 3] = [
    (Choice::Cancel, "Cancel"),
    (Choice::Exit, "Exit Luma"),
    (Choice::Tray, "Minimize to tray"),
];

struct Layout {
    area: Rect,
    buttons: [Rect; 3],
}
impl Layout {
    fn new(w: f32, h: f32) -> Self {
        let width = (w - 32.).min(480.);
        let area = rect((w - width) / 2., (h - 192.) / 2., width, 192.);
        let tray = rect(area.right() - 188., area.bottom() - 66., 162., 40.);
        let exit = rect(tray.x - 121., tray.y, 111., 40.);
        let cancel = rect(area.x + 23., tray.y, 86., 40.);
        Self {
            area,
            buttons: [cancel, exit, tray],
        }
    }
}

#[derive(Default)]
pub struct Prompt {
    force: Option<String>,
    update: Option<(String, String, bool)>,
    open: bool,
    island: Island,
    focus: usize,
    pub hover: Option<usize>,
}
impl Prompt {
    pub fn show(&mut self) {
        if !self.open || self.update.is_some() {
            self.update = None;
            self.force = None;
            self.focus = 2;
            self.hover = None;
            self.open = true;
        }
    }
    pub fn show_force(&mut self, title: &str, pid: u32) {
        self.update = None;
        self.force = Some(format!("{title}   ·   PID {pid}"));
        self.hover = None;
        self.focus = 0;
        self.open = true;
    }
    pub fn show_update(&mut self, version: &str, size: u64, ready: bool) {
        self.force = None;
        self.update = Some((
            format!("Luma {version} is available"),
            if ready {
                "Download verified. Luma will restart after installation.".into()
            } else {
                format!(
                    "Download {:.1} MB now. You choose when to restart.",
                    size as f64 / 1_000_000.
                )
            },
            ready,
        ));
        self.focus = 0;
        self.hover = None;
        self.open = true;
    }
    pub fn is_update(&self) -> bool {
        self.open && self.update.is_some()
    }

    fn buttons(&self) -> &'static [(Choice, &'static str)] {
        if matches!(self.update, Some((_, _, true))) {
            &[
                (Choice::Later, "Remind me later"),
                (Choice::Notes, "Release notes"),
                (Choice::Restart, "Install & restart"),
            ]
        } else if self.update.is_some() {
            &[
                (Choice::Later, "Remind me later"),
                (Choice::Notes, "Release notes"),
                (Choice::Update, "Update now"),
            ]
        } else if self.force.is_some() {
            &[(Choice::Cancel, "Cancel"), (Choice::Force, "Force quit")]
        } else {
            &BUTTONS
        }
    }
    fn layout(&self, w: f32, h: f32) -> Layout {
        let mut l = Layout::new(w, h);
        if self.update.is_some() {
            let width = (w - 32.).min(524.);
            let area = rect((w - width) / 2., (h - 220.) / 2., width, 220.);
            let bw = (width - 68.) / 3.;
            return Layout {
                area,
                buttons: std::array::from_fn(|i| {
                    rect(
                        area.x + 24. + i as f32 * (bw + 10.),
                        area.bottom() - 65.,
                        bw,
                        40.,
                    )
                }),
            };
        }
        if self.force.is_some() {
            l.buttons[1] = l.buttons[2];
        }
        l
    }
    pub fn dismiss(&mut self) {
        self.open = false;
    }
    pub fn blocks(&self) -> bool {
        self.open || self.moving()
    }
    pub fn moving(&self) -> bool {
        self.island.active()
    }
    pub fn tick(&mut self, motion: bool, now: Instant) {
        self.island.sync(self.open, motion, now);
        self.island.tick(now);
    }
    pub fn key(&mut self, key: VIRTUAL_KEY, shift: bool) -> Option<Choice> {
        if !self.open {
            return None;
        }
        self.hover = None;
        match key {
            VK_ESCAPE => return Some(Choice::Cancel),
            VK_RETURN | VK_SPACE => return Some(self.buttons()[self.focus].0),
            VK_LEFT | VK_RIGHT | VK_TAB => {
                let backwards = key == VK_LEFT || key == VK_TAB && shift;
                let n = self.buttons().len();
                self.focus = (self.focus + if backwards { n - 1 } else { 1 }) % n;
            }
            _ => (),
        }
        None
    }
    pub fn pointer(&mut self, w: f32, h: f32, x: f32, y: f32, click: bool) -> Option<Choice> {
        if !self.open || self.moving() {
            return None;
        }
        let l = self.layout(w, h);
        self.hover = l.buttons[..self.buttons().len()]
            .iter()
            .position(|b| b.contains(x, y));
        if !click {
            return None;
        }
        if !l.area.contains(x, y) {
            return Some(Choice::Cancel);
        }
        self.hover.map(|i| self.buttons()[i].0)
    }
    pub fn paint(&self, p: &Canvas, w: f32, h: f32, saving: bool) {
        let l = self.layout(w, h);
        let a = l.area;
        let Some(panel) = self
            .island
            .morph(rect(a.cx() - 28., a.cy() - 24., 56., 48.), a)
        else {
            return;
        };
        let text = rgb(0xf8f6ff);
        let accent = if self.force.is_some() {
            rgb(0xff94aa)
        } else {
            rgb(0xe8deff)
        };
        let dark = rgb(0x171822);
        let r = panel.radius + 6.;
        p.fill(p.area(), 0., rgb(0x050610).alpha(0.66 * panel.opacity));
        p.fill(panel.bounds, r, dark);
        p.stroke(panel.bounds, r, 1., text.alpha(0.16));
        p.clip(panel.bounds);
        p.layer(panel.rows, (1. - panel.rows) * 6., || {
            p.brand(rect(a.x + 28., a.y + 29., 30., 23.), rgb(0xffd8d1));
            p.text(
                if let Some((title, _, _)) = &self.update {
                    title
                } else if self.force.is_some() {
                    "Force quit game?"
                } else {
                    "Close Luma?"
                },
                rect(a.x + 72., a.y + 18., a.w - 96., 43.),
                24.,
                750,
                text,
                false,
            );
            if let Some(game) = &self.force {
                p.text(
                    game,
                    rect(a.x + 28., a.y + 58., a.w - 56., 25.),
                    15.,
                    600,
                    text,
                    false,
                );
            }
            p.text(
                if let Some((_, description, _)) = &self.update {
                    description
                } else if self.force.is_some() {
                    "Unsaved progress may be lost. Check the game first."
                } else {
                    "Minimize to keep Luma running in the system tray."
                },
                rect(
                    a.x + 28.,
                    a.y + if self.force.is_some() { 84. } else { 66. },
                    a.w - 52.,
                    30.,
                ),
                15.,
                450,
                rgb(0xc1c1d3),
                false,
            );
            if self.update.is_some() {
                p.text(
                    "Remind me later pauses this alert for 24 hours.",
                    rect(a.x + 28., a.y + 95., a.w - 56., 25.),
                    13.,
                    450,
                    rgb(0xaaa6bd),
                    false,
                );
            }
            for (i, (choice, label)) in self.buttons().iter().enumerate() {
                let b = l.buttons[i];
                let over = self.hover == Some(i);
                let primary = matches!(
                    choice,
                    Choice::Tray | Choice::Force | Choice::Update | Choice::Restart
                );
                let disabled = saving && *choice == Choice::Exit;
                let bg = if primary {
                    if over {
                        text
                    } else {
                        accent
                    }
                } else if over && !disabled {
                    text.alpha(0.15)
                } else if matches!(choice, Choice::Exit | Choice::Notes) {
                    text.alpha(0.07)
                } else {
                    text.alpha(0.)
                };
                p.fill(b, 20., bg);
                if self.focus == i
                    && self.hover.is_none()
                    && (!primary || self.force.is_some() || self.update.is_some())
                {
                    p.stroke(b.inset(-3., -3.), 23., 1.5, accent);
                }
                p.text(
                    if disabled { "Saving…" } else { label },
                    b,
                    14.,
                    600,
                    if primary {
                        dark
                    } else if disabled {
                        text.alpha(0.45)
                    } else {
                        text
                    },
                    true,
                );
            }
        });
        p.unclip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_prompt_defaults_to_later_and_distinguishes_restart() {
        let mut prompt = Prompt::default();
        for (ready, action) in [(false, Choice::Update), (true, Choice::Restart)] {
            prompt.show_update("1.2.3", 2849000, ready);
            prompt.tick(false, Instant::now());
            assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Later));
            prompt.key(VK_TAB, false);
            assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Notes));
            prompt.key(VK_RIGHT, false);
            assert_eq!(prompt.key(VK_RETURN, false), Some(action));
            for (w, h) in [(684., 420.), (1920., 1080.)] {
                let layout = prompt.layout(w, h);
                for (b, c) in layout
                    .buttons
                    .into_iter()
                    .zip([Choice::Later, Choice::Notes, action])
                {
                    assert_eq!(prompt.pointer(w, h, b.cx(), b.cy(), true), Some(c));
                }
            }
            prompt.show();
            assert!(!prompt.is_update());
            assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Tray));
        }
    }

    #[test]
    fn force_quit_defaults_to_cancel_and_requires_an_explicit_choice() {
        let mut prompt = Prompt::default();
        prompt.show_force("Test game", 123);
        assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Cancel));
        prompt.key(VK_TAB, false);
        assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Force));
        assert_eq!(prompt.key(VK_ESCAPE, false), Some(Choice::Cancel));
        prompt.dismiss();
        prompt.show();
        assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Tray));
    }
    #[test]
    fn default_tray_escape_and_keyboard_navigation() {
        let mut prompt = Prompt::default();
        prompt.show();
        assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Tray));
        prompt.key(VK_TAB, false);
        assert_eq!(prompt.key(VK_SPACE, false), Some(Choice::Cancel));
        prompt.key(VK_RIGHT, false);
        assert_eq!(prompt.key(VK_RETURN, false), Some(Choice::Exit));
        assert_eq!(prompt.key(VK_ESCAPE, false), Some(Choice::Cancel));
        prompt.dismiss();
        assert_eq!(prompt.key(VK_RETURN, false), None);
    }
    #[test]
    fn actions_follow_resize_and_ignore_clicks_during_motion() {
        let mut prompt = Prompt::default();
        let now = Instant::now();
        prompt.show();
        prompt.tick(true, now);
        assert_eq!(prompt.pointer(684., 420., 0., 0., true), None);
        prompt.tick(true, now + std::time::Duration::from_millis(340));
        for (w, h) in [(684., 420.), (1600., 900.)] {
            let l = Layout::new(w, h);
            for (i, b) in l.buttons.iter().enumerate() {
                assert_eq!(
                    prompt.pointer(w, h, b.cx(), b.cy(), true),
                    Some(BUTTONS[i].0)
                );
            }
            assert_eq!(prompt.pointer(w, h, 0., 0., true), Some(Choice::Cancel));
            assert_eq!(prompt.pointer(w, h, w / 2., h / 2., true), None);
        }
        prompt.dismiss();
        prompt.tick(false, now);
        assert!(!prompt.blocks());
    }
}
