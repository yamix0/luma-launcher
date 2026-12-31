//! Each control morphs from the header button, keeping its top-right corner fixed.
use crate::render::{rect, Rect};
use std::time::Instant;

#[derive(Clone, Copy, Default)]
struct Frame {
    width: f32,
    height: f32,
    content: f32,
}

#[derive(Default)]
pub struct Island {
    open: bool,
    frame: Frame,
    transition: Option<(Instant, Frame)>,
}

pub struct Panel {
    pub bounds: Rect,
    pub radius: f32,
    pub opacity: f32,
    pub rows: f32,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// A short overshoot followed by a soft landing. Keep the overshoot in
// geometry only, never in the alpha channels.
fn expand(t: f32) -> f32 {
    // Ease into motion instead of jumping by a large distance on frame one.
    let t = t.min(1.);
    let u = t * t * (2. - t) - 1.;
    1. + u * u * (1.75 * u + 0.75)
}

impl Island {
    pub fn active(&self) -> bool {
        self.transition.is_some()
    }
    pub fn expansion(&self) -> f32 {
        self.frame.width
    }

    pub fn sync(&mut self, open: bool, motion: bool, now: Instant) -> bool {
        if self.open == open && (motion || self.transition.is_none()) {
            return false;
        }
        self.open = open;
        if motion {
            // Reverse from the last rendered shape, including its content alpha.
            self.transition = Some((now, self.frame));
        } else {
            self.finish();
        }
        self.transition.is_some()
    }

    fn finish(&mut self) {
        let end = if self.open { 1. } else { 0. };
        self.frame = Frame {
            width: end,
            height: end,
            content: end,
        };
        self.transition = None;
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        let Some((start, from)) = self.transition else {
            return false;
        };
        let ms = now.saturating_duration_since(start).as_secs_f32() * 1000.;
        if ms >= if self.open { 310. } else { 300. } {
            self.finish();
            return false;
        }
        self.frame = if self.open {
            Frame {
                width: from.width + (1. - from.width) * expand(ms / 310.),
                height: from.height + (1. - from.height) * expand(ms / 275.),
                content: from.content + (1. - from.content) * smooth((ms - 65.) / 105.),
            }
        } else {
            // The text disappears before the shell folds back into the toolbar.
            Frame {
                width: from.width * (1. - smooth((ms - 38.) / 262.)),
                height: from.height * (1. - smooth((ms - 25.) / 250.)),
                content: from.content * (1. - smooth(ms / 68.)),
            }
        };
        true
    }

    pub fn panel(&self, button: Rect, menu: Rect) -> Option<Panel> {
        self.morph(
            button,
            rect(
                button.right() - menu.w,
                button.y,
                menu.w,
                menu.bottom() - button.y,
            ),
        )
    }

    pub fn morph(&self, button: Rect, target: Rect) -> Option<Panel> {
        let f = self.frame;
        if f.width <= 0. {
            return None;
        }
        Some(Panel {
            bounds: rect(
                button.x + (target.x - button.x) * f.width,
                button.y + (target.y - button.y) * f.height,
                button.w + (target.w - button.w) * f.width,
                button.h + (target.h - button.h) * f.height,
            ),
            radius: button.h * 0.5 - 5. * f.width,
            opacity: smooth(f.width / 0.42),
            rows: f.content,
        })
    }
}

#[derive(Default)]
pub struct HeartBounce {
    start: Option<(usize, Instant, f32)>,
    pub amount: f32,
}

impl HeartBounce {
    pub fn trigger(&mut self, id: usize, now: Instant) {
        self.start = Some((id, now, self.amount));
    }
    pub fn active(&self) -> bool {
        self.start.is_some()
    }
    pub fn update(&mut self, selected: Option<usize>, motion: bool, now: Instant) {
        let Some((id, start, from)) = self.start else {
            return;
        };
        let ms = now.saturating_duration_since(start).as_secs_f32() * 1000.;
        if !motion || selected != Some(id) || ms >= 320. {
            *self = Self::default();
            return;
        }
        self.amount = if ms < 55. {
            from + (-0.4 - from) * smooth(ms / 55.)
        } else if ms < 145. {
            -0.4 + 1.4 * smooth((ms - 55.) / 90.)
        } else if ms < 245. {
            1. - 1.12 * smooth((ms - 145.) / 100.)
        } else {
            -0.12 * (1. - smooth((ms - 245.) / 75.))
        };
    }
}

/// The second transition waits for the first to settle, even when Windows
/// reports the process immediately. This only affects presentation.
#[derive(Default)]
pub struct PlayIsland {
    launch: Island,
    running: Island,
    game: Option<usize>,
}

impl PlayIsland {
    pub fn update(&mut self, game: Option<usize>, waiting: bool, motion: bool, now: Instant) {
        if game.is_some() && self.game != game {
            *self = Self::default();
        }
        self.game = game;
        self.launch.sync(game.is_some(), motion, now);
        self.launch.tick(now);
        let ready = game.is_some() && !waiting && !self.launch.active();
        self.running.sync(ready, motion, now);
        self.running.tick(now);
    }

    pub fn active(&self) -> bool {
        self.launch.active() || self.running.active()
    }

    pub fn width(&self) -> f32 {
        150. + self.launch.expansion() * (64. - 38. * self.running.expansion())
    }

    // Blend out each label before revealing the next at its new position.
    pub fn layers(&self) -> (f32, f32, f32) {
        let a = self.launch.expansion().min(1.);
        let r = self.running.expansion().min(1.);
        (
            1. - smooth(a / 0.5),
            smooth((a - 0.5) / 0.5) * (1. - smooth(r / 0.5)) * self.launch.frame.content,
            smooth((r - 0.5) / 0.5) * self.running.frame.content,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn heart_bounce_settles_and_never_transfers_to_another_game() {
        let mut heart = HeartBounce::default();
        let now = Instant::now();
        heart.trigger(3, now);
        for (ms, expected) in [(55, -0.4), (145, 1.), (245, -0.12), (320, 0.)] {
            heart.update(Some(3), true, now + Duration::from_millis(ms));
            assert!((heart.amount - expected).abs() < 0.001);
        }
        assert!(!heart.active());
        heart.trigger(3, now);
        heart.update(Some(4), true, now);
        assert!(!heart.active());
        heart.trigger(3, now);
        heart.update(Some(3), false, now);
        assert!(!heart.active());
    }
    #[test]
    fn immediate_start_shows_launch_then_running_and_restores_play() {
        let mut play = PlayIsland::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        play.update(Some(7), false, true, now);
        assert!(play.active());
        play.update(Some(7), false, true, at(320));
        assert_eq!(play.layers(), (0., 1., 0.));
        assert_eq!(play.width(), 214.);
        play.update(Some(7), false, true, at(640));
        assert_eq!(play.layers(), (0., 0., 1.));
        assert_eq!(play.width(), 176.);
        assert!(!play.active());
        play.update(None, false, true, at(700));
        play.update(None, false, true, at(1020));
        assert_eq!(play.layers(), (1., 0., 0.));
        assert_eq!(play.width(), 150.);
        assert!(!play.active());
    }

    #[test]
    fn cancel_and_reduced_motion_do_not_leave_running_state() {
        let mut play = PlayIsland::default();
        let now = Instant::now();
        play.update(Some(1), true, true, now);
        let mid = now + Duration::from_millis(140);
        play.update(Some(1), true, true, mid);
        let width = play.width();
        play.update(None, false, true, mid);
        assert_eq!(play.width(), width);
        play.update(Some(2), false, false, mid);
        assert_eq!(play.layers(), (0., 0., 1.));
        assert!(!play.active());
        play.update(None, false, false, mid);
        assert_eq!(play.width(), 150.);
    }

    fn panel(island: &Island) -> Option<Panel> {
        island.panel(rect(300., 40., 42., 42.), rect(128., 90., 214., 92.))
    }

    #[test]
    fn repaint_and_reversal_preserve_the_visible_shape() {
        let now = Instant::now();
        let mut island = Island::default();
        assert!(island.sync(true, true, now));
        let middle = now + Duration::from_millis(70);
        assert!(island.tick(middle));
        let before = panel(&island).unwrap().bounds;
        assert_eq!(before.right(), 342.);
        assert!(before.w > 42. && before.w < 214.);
        assert!(!island.sync(true, true, middle));
        assert!(island.sync(false, true, middle));
        assert_eq!(panel(&island).unwrap().bounds, before);
        assert!(!island.tick(middle + Duration::from_millis(300)));
        assert!(panel(&island).is_none());
    }

    #[test]
    fn shell_stays_anchored_and_outlasts_the_content() {
        let mut island = Island::default();
        let start = Instant::now();
        island.sync(true, true, start);
        island.tick(start + Duration::from_millis(225));
        let peak = panel(&island).unwrap();
        assert!(peak.bounds.w > 214. && peak.bounds.w < 220.);
        assert_eq!(peak.bounds.y, 40.);
        let close = start + Duration::from_millis(310);
        assert!(!island.tick(close));
        island.sync(false, true, close);
        island.tick(close + Duration::from_millis(70));
        let fading = panel(&island).unwrap();
        assert_eq!(fading.rows, 0.);
        assert!(fading.bounds.w > 200.);
        island.sync(true, true, close + Duration::from_millis(70));
        assert_eq!(panel(&island).unwrap().bounds, fading.bounds);
        assert!(!island.sync(true, false, close + Duration::from_millis(71)));
        assert_eq!(panel(&island).unwrap().rows, 1.);
    }

    #[test]
    fn reduced_motion_opens_and_closes_without_a_timer() {
        let mut island = Island::default();
        let now = Instant::now();
        assert!(!island.sync(true, false, now));
        assert_eq!(panel(&island).unwrap().bounds, rect(128., 40., 214., 142.));
        assert!(!island.sync(false, false, now));
        assert!(panel(&island).is_none());
    }
}
