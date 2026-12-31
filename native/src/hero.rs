use crate::{
    artwork::{hero_key, Artwork},
    render::{Bitmap, Canvas, Rect},
};
use std::{rc::Rc, time::Instant};

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[derive(Clone, Copy)]
pub struct SlideFrame {
    pub id: usize,
    pub x: f32,
    pub opacity: f32,
    pub title: f32,
    pub zoom: f32,
}

struct Slide {
    direction: f32,
    from: SlideFrame,
    image: Option<Rc<Bitmap>>,
    logo: Option<Rc<Bitmap>>,
}

impl Slide {
    // One source per frame. A short dim interval separates unrelated crops.
    fn frame(&self, id: usize, age: f32, zoom: f32) -> SlideFrame {
        if age < 0.16 {
            let t = ease(age / 0.16);
            return SlideFrame {
                x: self.from.x - self.direction * 0.105 * t,
                opacity: self.from.opacity * (1. - t),
                title: self.from.title * (1. - ease(age / 0.14)),
                ..self.from
            };
        }
        let t = ((age - 0.16) / 0.29).clamp(0., 1.);
        SlideFrame {
            id,
            x: self.direction * 0.14 * (1. - t).powi(3),
            opacity: ease(t * 1.35),
            title: ease((age - 0.185) / 0.265),
            zoom,
        }
    }
}

#[derive(Default)]
pub struct Hero {
    scene: Option<(usize, bool)>,
    slide: Option<Slide>,
    outgoing: Option<usize>,
    current: Option<Rc<Bitmap>>,
    previous: Option<Rc<Bitmap>>,
    start: Option<Instant>,
    fade: Option<Instant>,
    age: f32,
    mix: f32,
    old_zoom: f32,
    detail_from: f32,
    detail_start: Option<Instant>,
    pub detail: f32,
}

impl Hero {
    pub fn navigate(&mut self, forward: bool, art: &Artwork) {
        let Some((id, true)) = self.scene else { return };
        if self.transitioning() {
            return;
        }
        let from = self.slide_frame().unwrap_or(SlideFrame {
            id,
            x: 0.,
            opacity: 1.,
            title: self.title(),
            zoom: self.zoom(),
        });
        let (image, logo) = if let Some(slide) = self.slide.as_ref().filter(|_| self.age < 0.16) {
            (slide.image.clone(), slide.logo.clone())
        } else {
            (
                self.current.clone(),
                art.retain_image(crate::artwork::logo_key(from.id)),
            )
        };
        self.slide = Some(Slide {
            direction: if forward { 1. } else { -1. },
            from,
            image,
            logo,
        });
        self.previous = None;
        self.current = None;
        self.fade = None;
        self.mix = 1.;
        self.age = 0.;
    }
    pub fn slide_frame(&self) -> Option<SlideFrame> {
        Some(
            self.slide
                .as_ref()?
                .frame(self.scene?.0, self.age, self.zoom()),
        )
    }
    pub fn slide_image(&self) -> Option<&Bitmap> {
        if self.age < 0.16 {
            self.slide.as_ref()?.image.as_deref()
        } else {
            self.current.as_deref()
        }
    }
    pub fn slide_logo(&self) -> Option<&Bitmap> {
        self.slide
            .as_ref()
            .filter(|_| self.age < 0.16)?
            .logo
            .as_deref()
    }
    pub fn still(detail: bool) -> Self {
        Self {
            age: 5.,
            mix: 1.,
            detail: if detail { 1. } else { 0. },
            ..Default::default()
        }
    }
    pub fn moving(&self) -> bool {
        self.start.is_some() || self.fade.is_some() || self.detail_start.is_some()
    }
    pub fn update(
        &mut self,
        scene: Option<(usize, bool)>,
        art: &Artwork,
        motion: bool,
        now: Instant,
    ) {
        let target = if scene.is_some_and(|(_, detail)| detail) {
            1.
        } else {
            0.
        };
        if !motion {
            *self = Self {
                scene,
                detail: target,
                age: 5.,
                mix: 1.,
                ..Self::default()
            };
            return;
        }
        if !matches!(scene, Some((_, true))) {
            self.slide = None;
        }
        if self.scene != scene || self.slide.is_some() && self.age == 0. && self.start.is_none() {
            if self.scene.map(|s| s.1) != scene.map(|s| s.1) {
                self.detail_from = self.detail;
                self.detail_start = (target != self.detail).then_some(now);
            }
            self.outgoing = match (self.scene, scene) {
                (Some((id, old)), Some((_, new))) if old == new && self.age >= 0.25 => Some(id),
                _ => None,
            };
            self.scene = scene;
            self.start = scene.map(|_| now);
        }
        if let Some(start) = self.detail_start {
            let duration = if target > 0. { 0.46 } else { 0.34 };
            let distance = (target - self.detail_from).abs().max(0.28);
            let t = now.saturating_duration_since(start).as_secs_f32() / (duration * distance);
            self.detail = self.detail_from + (target - self.detail_from) * ease(t);
            if t >= 1. {
                self.detail = target;
                self.detail_start = None;
            }
        }
        if scene.is_none() && self.detail == 0. {
            *self = Self::default();
            return;
        }
        if let Some((id, _)) = scene {
            let waiting = !art.hero_ready(id)
                && self
                    .start
                    .is_some_and(|start| now.saturating_duration_since(start).as_secs_f32() < 0.45);
            let image = [hero_key(id), id]
                .into_iter()
                .filter(|&k| !art.is_icon(k))
                .find_map(|k| art.retain_image(k));
            let changed = match (&self.current, &image) {
                (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
                (None, None) => false,
                _ => true,
            };
            if changed && self.slide.is_some() && (!waiting || self.age >= 0.16) {
                self.current = image;
                self.previous = None;
                self.mix = 1.;
                self.fade = None;
            } else if changed && (!waiting || self.transitioning() && self.current.is_none()) {
                // Retain only the dominant image when another selection interrupts a fade.
                if self.mix >= 0.5 || self.previous.is_none() {
                    self.previous = self.current.take();
                    self.old_zoom = self.zoom();
                }
                self.current = image;
                if self.transitioning() && self.previous.is_none() {
                    self.mix = 1.;
                    self.fade = None;
                } else {
                    self.fade = Some(now);
                }
            }
        }
        if let Some(start) = self.fade {
            self.mix = ease(now.saturating_duration_since(start).as_secs_f32() / 0.38);
            if self.mix >= 1. {
                self.previous = None;
                self.fade = None;
            }
        }
        if let Some(start) = self.start {
            self.age = now.saturating_duration_since(start).as_secs_f32();
            if self.age >= 0.46 {
                self.slide = None;
            }
            if self.age >= 4.5 || (self.current.is_none() && self.age >= 0.55) {
                self.start = None;
            }
        }
    }
    pub fn image_bounds(&self, r: Rect) -> Rect {
        let zoom = self.zoom();
        r.inset(-r.w * zoom * 0.5, -r.h * zoom * 0.5)
            .offset(-r.w * zoom * 0.3, 0.)
    }
    fn zoom(&self) -> f32 {
        if self.current.is_none() {
            return 0.;
        }
        0.028 * ease(self.age / 4.5)
    }
    pub fn outgoing(&self) -> Option<(usize, f32)> {
        self.outgoing
            .filter(|_| self.age < 0.15)
            .map(|id| (id, 1. - ease(self.age / 0.15)))
    }
    pub fn return_origin(&self, original: Rect, slot: Rect) -> Rect {
        if self.scene.is_some() {
            return original;
        }
        if self.detail_from >= 1. {
            return slot;
        }
        let t = ease(self.detail / self.detail_from.max(0.001));
        let mix = |a: f32, b: f32| a + (b - a) * t;
        crate::render::rect(
            mix(slot.x, original.x),
            mix(slot.y, original.y),
            mix(slot.w, original.w),
            mix(slot.h, original.h),
        )
    }
    pub fn transitioning(&self) -> bool {
        self.detail_start.is_some()
    }
    pub fn bounds(&self, from: Rect, to: Rect) -> Rect {
        let blend = |a: f32, b: f32| a + (b - a) * self.detail;
        crate::render::rect(
            blend(from.x, to.x),
            blend(from.y, to.y),
            blend(from.w, to.w),
            blend(from.h, to.h),
        )
    }
    // The cover and hero may have entirely different crops or lettering.
    // Bridge them through the cached low-resolution backdrop, never each other.
    fn flight_weights(&self) -> (f32, f32) {
        let t = self.detail;
        (1. - ease((t - 0.28) / 0.17), ease((t - 0.45) / 0.25))
    }
    pub fn paint_flight(
        &self,
        p: &Canvas,
        r: Rect,
        radius: f32,
        cover: &Bitmap,
        soft: Option<&Bitmap>,
    ) {
        let Some(image) = self
            .current
            .as_deref()
            .filter(|pic| !std::ptr::eq(*pic, cover))
        else {
            p.image(cover, r, radius, 1.);
            return;
        };
        let (a, b) = self.flight_weights();
        if a < 1. && b < 1. {
            p.fill(r, radius, crate::render::rgb(0x121421));
            if let Some(bg) = soft {
                p.image(bg, r, radius, 0.85);
            }
        }
        if a > 0. {
            p.image(cover, r, radius, a);
        }
        if b > 0. {
            p.image(image, r, radius, b);
        }
    }
    pub fn grid_alpha(&self) -> f32 {
        1. - ease(self.detail / 0.64)
    }
    pub fn control_alpha(&self) -> f32 {
        ease((self.detail - 0.64) / 0.36)
    }
    pub fn title(&self) -> f32 {
        ease((self.age - 0.065) / 0.30)
    }
    pub fn actions(&self) -> f32 {
        ease((self.age - 0.15) / 0.32)
    }
    pub fn paint(&self, p: &Canvas, r: Rect, fallback: Option<&Bitmap>) {
        let draw = |image: &Bitmap, zoom: f32, alpha: f32| {
            p.image(
                image,
                r.inset(-r.w * zoom * 0.5, -r.h * zoom * 0.5)
                    .offset(-r.w * zoom * 0.3, 0.),
                0.,
                alpha,
            );
        };
        if self.detail > 0. && self.previous.is_some() {
            // A late hero replacing a temporary cover also uses one sharp source at a time.
            if self.mix < 0.5 {
                if let Some(old) = &self.previous {
                    draw(old, self.old_zoom, 1. - ease(self.mix * 2.));
                }
            } else if let Some(new) = &self.current {
                draw(new, self.zoom(), ease(self.mix * 2. - 1.));
            }
            return;
        }
        if let Some(pic) = &self.previous {
            draw(
                pic,
                self.old_zoom,
                if self.current.is_some() {
                    1.
                } else {
                    1. - self.mix
                },
            );
        }
        if let Some(pic) =
            self.current
                .as_deref()
                .or_else(|| if self.start.is_none() { fallback } else { None })
        {
            draw(pic, self.zoom(), self.mix);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn detail_slide_switches_both_layers_at_zero_opacity_in_either_direction() {
        for direction in [-1., 1.] {
            let slide = Slide {
                direction,
                from: SlideFrame {
                    id: 21,
                    x: 0.,
                    opacity: 1.,
                    title: 1.,
                    zoom: 0.,
                },
                image: None,
                logo: None,
            };
            let old = slide.frame(4, 0.08, 0.);
            let pivot = slide.frame(4, 0.16, 0.);
            let new = slide.frame(4, 0.28, 0.);
            assert_eq!((old.id, new.id), (21, 4));
            assert!(old.x * direction < 0. && new.x * direction > 0.);
            assert_eq!((pivot.opacity, pivot.title), (0., 0.));
            let end = slide.frame(4, 0.46, 0.);
            assert_eq!((end.x, end.opacity, end.title), (0., 1., 1.));
        }
    }
    #[test]
    fn arrow_reversal_starts_at_the_displayed_frame_and_clears_on_exit() {
        let art = Artwork::new(Default::default(), false, || {});
        let now = Instant::now();
        let mut h = Hero::still(true);
        h.scene = Some((7, true));
        h.navigate(true, &art);
        h.update(Some((2, true)), &art, true, now);
        let mid = now + Duration::from_millis(264);
        h.update(Some((2, true)), &art, true, mid);
        let before = h.slide_frame().unwrap();
        h.navigate(false, &art);
        h.update(Some((7, true)), &art, true, mid);
        let after = h.slide_frame().unwrap();
        assert_eq!(
            (after.id, after.x, after.opacity),
            (before.id, before.x, before.opacity)
        );
        h.update(None, &art, true, mid);
        assert!(h.slide_frame().is_none());
        h.update(Some((7, true)), &art, false, mid);
        assert!(!h.moving());
    }
    #[test]
    fn cover_and_hero_never_share_a_sharp_frame() {
        let mut h = Hero::default();
        for step in 0..=1000 {
            h.detail = step as f32 / 1000.;
            let (cover, hero) = h.flight_weights();
            assert!(cover == 0. || hero == 0.);
        }
    }
    #[test]
    fn shared_card_reverses_from_rendered_bounds_and_lands_on_slot() {
        use crate::render::rect;
        let now = Instant::now();
        let art = Artwork::new(Default::default(), false, || {});
        let mut h = Hero::default();
        let from = rect(65., 160., 270., 150.);
        let slot = from.inset(5., 3.);
        let to = rect(200., 0., 1100., 620.);
        h.update(Some((0, true)), &art, true, now);
        assert_eq!(h.bounds(from, to), from);
        let mid = now + Duration::from_millis(230);
        h.update(Some((0, true)), &art, true, mid);
        let bounds = h.bounds(from, to);
        assert!(bounds.w > from.w && bounds.w < to.w);
        h.update(None, &art, true, mid);
        assert_eq!(h.bounds(h.return_origin(from, slot), to), bounds);
        h.update(None, &art, true, mid + Duration::from_millis(300));
        assert_eq!(h.bounds(h.return_origin(from, slot), to), slot);
        assert!(!h.transitioning());
    }
    #[test]
    fn layers_arrive_in_order_and_reverse_detail_without_a_jump() {
        let art = Artwork::new(Default::default(), false, || {});
        let mut h = Hero::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        h.update(Some((1, true)), &art, true, start);
        h.update(Some((1, true)), &art, true, at(130));
        assert!(h.title() > 0. && h.actions() == 0.);
        let mid = h.detail;
        assert!(mid > 0. && mid < 1.);
        assert_eq!(h.control_alpha(), 0.);
        assert!(h.grid_alpha() > 0.);
        h.update(None, &art, true, at(130));
        assert_eq!(h.detail, mid);
        h.update(None, &art, true, at(460));
        assert!(!h.moving());
    }
    #[test]
    fn new_game_restarts_layers_only_once_and_reduced_motion_is_immediate() {
        let art = Artwork::new(Default::default(), false, || {});
        let mut h = Hero::default();
        let start = Instant::now();
        h.update(Some((1, false)), &art, true, start);
        let now = start + Duration::from_secs(1);
        h.update(Some((1, false)), &art, true, now);
        assert_eq!(h.actions(), 1.);
        h.update(Some((2, false)), &art, true, now);
        assert_eq!(h.outgoing(), Some((1, 1.)));
        assert_eq!(h.title(), 0.);
        h.update(Some((3, true)), &art, false, now);
        assert_eq!((h.title(), h.actions(), h.detail), (1., 1., 1.));
        assert!(!h.moving());
    }
}
