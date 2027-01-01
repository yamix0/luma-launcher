use crate::{
    island::Island,
    render::{rect, rgb, Canvas, Rect},
};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Instant};

pub struct Row {
    original: Value,
    pub record: Value,
    source: String,
    status: String,
    reason: String,
    selected: bool,
    locked: bool,
    changed: bool,
}
impl Row {
    pub fn available(&self) -> bool {
        !self.locked
    }
    pub fn new(mut item: Value) -> Self {
        let mut record = item["record"].take();
        if let Some(file) = record["file"].as_str() {
            record["file"] = json!(file.replace('/', r"\"));
        }
        let locked = item["status"] == "existing"
            || item["existing"].as_array().is_some_and(|a| !a.is_empty());
        let status = if locked {
            "In library"
        } else if item["status"] == "review" {
            "Review"
        } else {
            "New"
        };
        let reason = if item["engine"] == "Portable"
            && item["reviewReasons"][0] == "close executable scores"
        {
            "Multiple game executables · Check the path or use Choose EXE".to_string()
        } else {
            item["reviewReasons"]
                .get(0)
                .filter(|reason| item["engine"] != "Portable" || *reason != "insufficient evidence")
                .or_else(|| item["evidence"].get(0))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        Self {
            original: record.clone(),
            record,
            source: if item["engine"] == "Portable" {
                "Portable".into()
            } else {
                item["source"].as_str().unwrap_or("Local").into()
            },
            status: status.into(),
            reason,
            selected: !locked && status == "New",
            locked,
            changed: false,
        }
    }
    fn path(&self) -> &str {
        self.record["launcher"]
            .as_str()
            .or_else(|| self.record["file"].as_str())
            .unwrap_or_default()
    }
    fn toggle(&mut self) {
        if !self.locked {
            self.selected = !self.selected;
        }
    }
    fn replace(&mut self, path: PathBuf) {
        if self.locked {
            return;
        }
        self.record = json!({"title":self.original["title"],"file":path,"direct":true});
        self.changed = true;
        self.selected = true;
    }
}
#[derive(Default, PartialEq)]
enum State {
    #[default]
    Closed,
    Scanning,
    Ready,
    Saving,
}
#[derive(Default)]
pub struct Review {
    state: State,
    rows: Vec<Row>,
    cursor: Option<usize>,
    start: usize,
    pub notice: String,
    pub deep: Option<luma_native::Progress>,
    island: Island,
    pub skipped: bool,
    pub pointer: Option<(f32, f32)>,
}
pub enum Action {
    Choose(usize),
    Save(Vec<Value>),
    Cancel,
    None,
}
struct Layout {
    area: Rect,
    list: Rect,
    count: usize,
    cancel: Rect,
    save: Rect,
    prev: Rect,
    next: Rect,
    select: Rect,
}
impl Layout {
    fn new(w: f32, h: f32, rows: usize) -> Self {
        let width = (w - 48.).min(780.);
        let count = (((h - 215.) / 76.).floor() as usize)
            .clamp(1, 7)
            .min(rows.max(2));
        let height = 166. + 76. * count as f32;
        let area = rect((w - width) * 0.5, (h - height) * 0.5, width, height);
        let list = rect(area.x + 20., area.y + 90., area.w - 40., count as f32 * 76.);
        let save = rect(area.right() - 185., area.bottom() - 56., 161., 38.);
        let cancel = rect(save.x - 104., save.y, 94., 38.);
        let prev = rect(list.x, save.y, 38., 38.);
        let next = prev.offset(48., 0.);
        let select = rect(area.right() - 140., area.y + 22., 116., 38.);
        Self {
            area,
            list,
            count,
            cancel,
            save,
            prev,
            next,
            select,
        }
    }
    fn row(&self, i: usize) -> Rect {
        rect(self.list.x, self.list.y + i as f32 * 76., self.list.w, 70.)
    }
    fn choose(r: Rect) -> Rect {
        rect(r.right() - 130., r.y + 17., 116., 36.)
    }
}
impl Review {
    pub fn active(&self) -> bool {
        self.state != State::Closed
    }
    pub fn saving(&self) -> bool {
        self.state == State::Saving
    }
    pub fn moving(&self) -> bool {
        self.island.active()
    }
    pub fn blocks(&self) -> bool {
        self.active() || self.moving()
    }
    pub fn tick(&mut self, motion: bool, now: Instant) {
        self.island.sync(self.active(), motion, now);
        self.island.tick(now);
        if !self.blocks() {
            self.rows.clear();
        }
    }
    pub fn begin(&mut self, skipped: bool) {
        self.deep = None;
        self.state = State::Scanning;
        self.rows.clear();
        self.start = 0;
        self.cursor = None;
        self.skipped = skipped;
        self.notice.clear();
        self.pointer = None;
    }
    pub fn ready(&mut self, rows: Vec<Row>, notice: String) {
        self.rows = rows;
        self.state = State::Ready;
        self.notice = notice;
    }
    pub fn fail(&mut self, message: String) {
        self.state = State::Ready;
        self.notice = message;
    }
    pub fn dismiss(&mut self) {
        self.state = State::Closed;
    }
    pub fn replace(&mut self, i: usize, path: PathBuf) {
        if let Some(row) = self.rows.get_mut(i) {
            row.replace(path);
            self.notice.clear();
        }
    }
    pub fn scroll(&mut self, w: f32, h: f32, step: isize) {
        self.start = self.start.saturating_add_signed(step).min(
            self.rows
                .len()
                .saturating_sub(Layout::new(w, h, self.rows.len()).count),
        );
    }
    fn selected(&self) -> usize {
        self.rows.iter().filter(|r| r.selected).count()
    }
    pub fn focus_row(&mut self, w: f32, h: f32, down: bool) {
        if self.rows.is_empty() || self.state != State::Ready {
            return;
        }
        let count = Layout::new(w, h, self.rows.len()).count;
        let i = self.cursor.map_or(self.start, |i| {
            if down {
                (i + 1).min(self.rows.len() - 1)
            } else {
                i.saturating_sub(1)
            }
        });
        self.start = self.start.min(i).max((i + 1).saturating_sub(count));
        self.cursor = Some(i);
        self.pointer = None;
    }
    pub fn keyboard_target(&self, w: f32, h: f32, confirm: bool, choose: bool) -> Option<Rect> {
        if self.state != State::Ready {
            return None;
        }
        let layout = Layout::new(w, h, self.rows.len());
        if confirm {
            return Some(layout.save);
        }
        let i = self.cursor?.checked_sub(self.start)?;
        if i >= layout.count {
            return None;
        }
        let row = layout.row(i);
        Some(if choose { Layout::choose(row) } else { row })
    }
    pub fn click(&mut self, w: f32, h: f32, x: f32, y: f32) -> Action {
        if self.saving() || !self.active() || self.moving() {
            return Action::None;
        }
        let l = Layout::new(w, h, self.rows.len());
        if l.cancel.contains(x, y) {
            return Action::Cancel;
        }
        if self.state != State::Ready {
            return Action::None;
        }
        if l.save.contains(x, y) && self.selected() > 0 {
            self.state = State::Saving;
            return Action::Save(
                self.rows
                    .iter()
                    .filter(|r| r.selected && !r.locked)
                    .map(|r| r.record.clone())
                    .collect(),
            );
        }
        if l.prev.contains(x, y) {
            self.scroll(w, h, -(l.count as isize));
        }
        if l.next.contains(x, y) {
            self.scroll(w, h, l.count as isize);
        }
        if l.select.contains(x, y) {
            let on = self.selected() == 0;
            for r in &mut self.rows {
                r.selected = on && !r.locked;
            }
        }
        for i in 0..l.count {
            let r = l.row(i);
            if !r.contains(x, y) {
                continue;
            }
            let Some(row) = self.rows.get_mut(self.start + i) else {
                break;
            };
            if row.locked {
                break;
            }
            if Layout::choose(r).contains(x, y) {
                if !row.changed {
                    return Action::Choose(self.start + i);
                }
                row.record = row.original.clone();
                row.changed = false;
            } else {
                row.toggle();
            }
        }
        Action::None
    }
    pub fn paint(&self, p: &Canvas, w: f32, h: f32, anchor: Rect) {
        let l = Layout::new(w, h, self.rows.len());
        let Some(panel) = self.island.morph(anchor, l.area) else {
            return;
        };
        let accent = rgb(0xe8deff);
        let ink = rgb(0x171522);
        let text = rgb(0xf8f6ff);
        let muted = rgb(0xb1aec2);
        p.fill(p.area(), 0., rgb(0x060813).alpha(0.68 * panel.opacity));
        p.fill(panel.bounds, panel.radius + 7., rgb(0x161722));
        p.stroke(panel.bounds, panel.radius + 7., 1., text.alpha(0.17));
        p.clip(panel.bounds);
        p.layer(panel.rows, (1. - panel.rows) * 8., || {
            let n = self.selected();
            let area = l.area;
            let title = match self.state {
                State::Scanning if self.deep.is_some() => "Deep scan",
                State::Scanning => "Scanning libraries…",
                State::Saving => "Saving selection…",
                _ if self.deep.is_some() => "Deep scan results",
                _ if self.skipped => "Review skipped games",
                _ => "Review games",
            };
            p.text(
                title,
                rect(area.x + 28., area.y + 15., area.w - 205., 36.),
                24.,
                750,
                text,
                false,
            );
            let summary = if !self.notice.is_empty() {
                self.notice.clone()
            } else if let Some(progress) = &self.deep {
                if self.state == State::Scanning {
                    format!(
                        "{} folders checked   ·   {} possible games   ·   {} unreadable",
                        progress.folders, progress.found, progress.unreadable
                    )
                } else {
                    format!(
                        "{} folders   ·   {} found   ·   {} in library   ·   {} selected",
                        progress.folders,
                        self.rows.len(),
                        self.rows.iter().filter(|row| row.locked).count(),
                        n
                    )
                }
            } else if self.rows.is_empty() && self.state == State::Ready {
                "No matching games found".into()
            } else {
                format!(
                    "{} found   ·   {} selected   ·   Space to select, F2 for EXE, Ctrl+Enter to add",
                    self.rows.len(),
                    n
                )
            };
            p.text(
                &summary,
                rect(area.x + 28., area.y + 51., area.w - 60., 28.),
                14.,
                500,
                if self.notice.is_empty() {
                    muted
                } else {
                    rgb(0xffc999)
                },
                false,
            );
            if let Some(progress) = self.deep.as_ref().filter(|_| self.state == State::Scanning) {
                let card = l.list;
                p.fill(card, 16., accent.alpha(0.06));
                let line = rect(card.x + 20., card.cy() - 29., card.w - 40., 26.);
                p.text(
                    if progress.current.as_os_str().is_empty() {
                        "Preparing preview…"
                    } else {
                        "Checking folder"
                    },
                    line,
                    15.,
                    650,
                    accent,
                    false,
                );
                p.text(
                    &progress.current.to_string_lossy(),
                    line.offset(0., 30.),
                    14.,
                    450,
                    muted,
                    false,
                );
            }
            let button = |r: Rect, name: &str, primary: bool, enabled: bool| {
                let hovered = self.pointer.is_some_and(|(x, y)| r.contains(x, y));
                let a = if enabled { 1. } else { 0.38 };
                p.fill(
                    r,
                    r.h / 2.,
                    if primary {
                        accent.alpha(a)
                    } else {
                        text.alpha(if hovered && enabled { 0.16 } else { 0.07 })
                    },
                );
                p.text(
                    name,
                    r,
                    14.,
                    650,
                    if primary { ink } else { text.alpha(a) },
                    true,
                );
            };
            if !self.rows.is_empty() {
                button(
                    l.select,
                    if n > 0 {
                        "Clear selection"
                    } else {
                        "Select all"
                    },
                    false,
                    self.rows.iter().any(|r| !r.locked),
                );
            }
            for (i, row) in self.rows.iter().skip(self.start).take(l.count).enumerate() {
                let r = l.row(i);
                let hovered = self.pointer.is_some_and(|(x, y)| r.contains(x, y));
                p.fill(
                    r,
                    16.,
                    accent.alpha(if hovered && !row.locked {
                        0.12
                    } else if row.selected {
                        0.08
                    } else {
                        0.035
                    }),
                );
                if self.cursor==Some(self.start+i){p.stroke(r,16.,1.4,accent);}
                let check = rect(r.x + 14., r.cy() - 10., 20., 20.);
                if row.selected {
                    p.fill(check, 6., accent);
                    p.icon('\u{e73e}', check, 14., ink);
                } else if row.locked {
                    p.icon('\u{e72e}', check, 15., muted);
                } else {
                    p.stroke(check, 6., 1.5, muted);
                }
                let left = r.x + 48.;
                let width = r.w - 194.;
                let name = row.record["title"].as_str().unwrap_or("Untitled");
                let source = if row.changed {
                    "Local EXE"
                } else {
                    &row.source
                };
                p.text(
                    name,
                    rect(left, r.y + 5., width - 150., 24.),
                    16.,
                    700,
                    text,
                    false,
                );
                let status = format!("{}  ·  {}", source, row.status);
                p.text(
                    &status,
                    rect(left + width - 149., r.y + 5., 153., 24.),
                    13.,
                    600,
                    if row.status == "Review" {
                        rgb(0xffca91)
                    } else {
                        accent
                    },
                    false,
                );
                let mut path = row.path();
                let mut clipped = false;
                if let Some((cut, _)) = path.char_indices().rev().nth(110) {
                    path = &path[cut..];
                    clipped = true;
                }
                while path.len() > 4 && p.measure(path, 13., 450) > width - 16. {
                    path = &path[path.char_indices().nth(4).map_or(path.len(), |(i, _)| i)..];
                    clipped = true;
                }
                p.text(
                    &format!("{}{path}", if clipped { "…" } else { "" }),
                    rect(left, r.y + 27., width, 20.),
                    13.,
                    450,
                    muted,
                    false,
                );
                let detail = if row.changed {
                    "Direct launch · replaces store or launcher for this entry".into()
                } else if let Some(watch) = row.record["watch"].as_str() {
                    format!(
                        "Track  ·  {}",
                        watch.rsplit(['\\', '/']).next().unwrap_or(watch)
                    )
                } else {
                    row.reason.clone()
                };
                p.text(
                    &detail,
                    rect(left, r.y + 46., width, 19.),
                    12.,
                    500,
                    muted,
                    false,
                );
                if !row.locked {
                    button(
                        Layout::choose(r),
                        if row.changed {
                            "Reset EXE"
                        } else {
                            "Choose EXE"
                        },
                        false,
                        true,
                    );
                }
            }
            if self.rows.len() > l.count {
                button(l.prev, "‹", false, self.start > 0);
                button(l.next, "›", false, self.start + l.count < self.rows.len());
                p.text(
                    &format!(
                        "{}–{} of {}",
                        self.start + 1,
                        (self.start + l.count).min(self.rows.len()),
                        self.rows.len()
                    ),
                    rect(l.next.right() + 12., l.next.y, 140., 38.),
                    13.,
                    550,
                    muted,
                    false,
                );
            }
            button(l.cancel, "Cancel", false, !self.saving());
            let action = if self.skipped {
                format!("Save {n} to Removed")
            } else {
                format!("Add selected ({n})")
            };
            button(l.save, &action, true, n > 0 && !self.saving());
        });
        p.unclip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_rows_require_opt_in_and_show_evidence() {
        let item = json!({"engine":"Portable","status":"review","record":{"title":"Demo","file":"Demo.exe"},"reviewReasons":["insufficient evidence"],"evidence":["Game runtime and packaged assets"]});
        let row = Row::new(item);
        assert!(!row.selected && row.available());
        assert_eq!(row.reason, "Game runtime and packaged assets");
        assert_eq!(row.source, "Portable");
    }
    fn sample(status: &str) -> Row {
        Row::new(
            json!({"status":status,"source":"Steam","record":{"file":"C:\\Demo","title":"Demo","steam":"42"}}),
        )
    }
    #[test]
    fn only_explicit_confirmation_returns_selected_records() {
        let mut modal = Review::default();
        modal.begin(false);
        modal.ready(
            vec![sample("existing"), sample("review"), sample("new")],
            String::new(),
        );
        modal.tick(false, Instant::now());
        let layout = Layout::new(720., 470., 3);
        let hit = |v: &mut Review, r: Rect| v.click(720., 470., r.cx(), r.cy());
        assert_eq!(modal.selected(), 1);
        assert!(matches!(hit(&mut modal, layout.row(0)), Action::None));
        assert!(matches!(
            hit(&mut modal, Layout::choose(layout.row(1))),
            Action::Choose(1)
        ));
        modal.replace(1, PathBuf::from(r"C:\New.exe"));
        assert_eq!(modal.selected(), 2);
        assert!(matches!(hit(&mut modal, layout.cancel), Action::Cancel));
        let Action::Save(records) = hit(&mut modal, layout.save) else {
            panic!("expected save")
        };
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["file"], r"C:\New.exe");
        assert!(records[0]["steam"].is_null());
        assert_eq!(records[1]["steam"], "42");
        assert!(matches!(hit(&mut modal, layout.save), Action::None));
    }
    #[test]
    fn reset_restores_store_launch_and_existing_is_locked() {
        let mut review = Review::default();
        review.begin(false);
        review.ready(vec![sample("existing"), sample("new")], String::new());
        review.tick(false, Instant::now());
        review.replace(0, "ignored.exe".into());
        assert!(!review.rows[0].selected);
        review.replace(1, "local.exe".into());
        let r = Layout::choose(Layout::new(690., 420., 2).row(1));
        review.click(690., 420., r.cx(), r.cy());
        assert_eq!(review.rows[1].record, review.rows[1].original);
        review.dismiss();
        review.tick(false, Instant::now());
        assert!(review.rows.is_empty() && !review.blocks());
    }
}
