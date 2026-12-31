use crate::close_prompt::Choice;
use crate::discovery::{Locations, Outcome, Scanner};
use crate::render::{rect, rgb, Canvas, Rect, Renderer};
use crate::review::Action;
use crate::tray::{Tray, TRAY};
use crate::{artwork::Artwork, library, view::View};
use crate::{
    downloads::{Kind, Source},
    profile::Management,
    view::{Editor, Menu, Page},
};
use crate::{
    playback::Session,
    profile::{Change, Edit, Profile, Writer},
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::ValidateRect},
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{Controls::Dialogs::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Copy)]
enum FileChoice {
    Scan,
    Game,
    Artwork,
    Launcher,
    Watch,
}
const IMAGES: u32 = WM_APP + 1;
const BENCH: u32 = WM_APP + 2;
const WAKE: u32 = WM_APP + 3;
const SCAN: u32 = WM_APP + 5;
const UPDATE: u32 = WM_APP + 6;
const ART_FOUND: u32 = WM_APP + 8;
const SAVED: u32 = WM_APP + 7;
const HIDE_AFTER_LAUNCH: usize = 4;
const MOUSE_LEAVE: u32 = 0x02A3;
const TICK: usize = 1;
const CHECK_UPDATES: usize = 2;
const ANIMATION: usize = 3;
const TITLE: windows::core::PCWSTR = w!("Luma  •  Library");

pub fn show_error(error: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(error), TITLE, MB_OK | MB_ICONERROR);
    }
}

thread_local! {
    static EVENTS: RefCell<VecDeque<(u32,WPARAM,LPARAM)>> = const {RefCell::new(VecDeque::new())};
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        WM_PAINT => unsafe {
            let _ = ValidateRect(Some(hwnd), None);
            EVENTS.with(|events| events.borrow_mut().push_back((msg, w, l)));
        },
        WM_ERASEBKGND => return LRESULT(1),
        WM_GETMINMAXINFO => unsafe {
            let scale = GetDpiForWindow(hwnd) as f32 / 96.;
            let info = &mut *(l.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: (730. * scale) as i32,
                y: (470. * scale) as i32,
            };
        },
        WM_DPICHANGED => unsafe {
            let area = &*(l.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        },
        WM_SIZE | WM_CLOSE | WM_TIMER | WM_MOUSEMOVE | MOUSE_LEAVE | WM_LBUTTONDOWN
        | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_KEYDOWN | WM_CHAR | IMAGES | BENCH | TRAY | SCAN
        | UPDATE | SAVED | ART_FOUND => {
            EVENTS.with(|events| events.borrow_mut().push_back((msg, w, l)));
            // GetMessageW can deliver a sent resize without returning to the loop.
            if msg == WM_SIZE || msg == WM_CLOSE {
                let _ = unsafe { PostMessageW(Some(hwnd), WAKE, WPARAM(0), LPARAM(0)) };
            }
        }
        WAKE => (),
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    LRESULT(0)
}

fn create_window(benchmark: bool, icon: HICON) -> windows::core::Result<HWND> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("LumaNativeLibrary");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let dpi = GetDpiForSystem();
        let style = WS_OVERLAPPEDWINDOW;
        let ex = WINDOW_EX_STYLE::default();
        let mut area = RECT {
            left: 0,
            top: 0,
            right: 1280 * dpi as i32 / 96,
            bottom: 800 * dpi as i32 / 96,
        };
        AdjustWindowRectExForDpi(&mut area, style, false, ex, dpi)?;
        let (mut w, mut h) = (area.right - area.left, area.bottom - area.top);
        if !benchmark {
            w = w.min(GetSystemMetrics(SM_CXSCREEN));
            h = h.min(GetSystemMetrics(SM_CYSCREEN) - 50);
        }
        let hwnd = CreateWindowExW(
            ex,
            class,
            TITLE,
            style,
            (GetSystemMetrics(SM_CXSCREEN) - w) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - h) / 2,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )?;
        let dark = 1i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            4,
        );
        Ok(hwnd)
    }
}

fn size(hwnd: HWND) -> windows::core::Result<(f32, f32, f32)> {
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r)? };
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.;
    Ok((r.right as f32 / scale, r.bottom as f32 / scale, scale))
}

pub struct App {
    pub view: View,
    pub art: Artwork,
    renderer: Renderer,
    scroll_target: Option<f32>,
    pub(crate) effects: crate::effects::Effects,
    press: Option<(Rect, Instant)>,
    hero: crate::hero::Hero,
    scanner: Scanner,
    updater: Option<crate::updater::Updater>,
    scale: f32,
    high_surrogate: Option<u16>,
    profile: Profile,
    writer: Writer,
    closing: bool,
    hwnd: HWND,
    session: Option<Session>,
    minimized: bool,
    tray: Option<Tray>,
    icon: HICON,
    auto_return: bool,
    finding: bool,
}

impl App {
    fn schedule_frame(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), ANIMATION, 16, None);
        }
    }

    pub fn press(&mut self, bounds: Rect) -> windows::core::Result<()> {
        if self.effects.press {
            self.press = Some((bounds, Instant::now()));
            self.schedule_frame();
        }
        Ok(())
    }

    pub fn scroll(&mut self, delta: f32) -> windows::core::Result<()> {
        let target =
            (self.scroll_target.unwrap_or(self.view.scroll) + delta).clamp(0., self.view.limit());
        if self.effects.scroll && target != self.view.scroll {
            self.scroll_target = Some(target);
            self.schedule_frame();
        } else {
            self.view.scroll_to(target);
            self.scroll_target = None;
        }
        Ok(())
    }

    fn animate(&mut self) {
        if let Some(target) = self.scroll_target {
            let distance = target - self.view.scroll;
            if distance.abs() < 1. || !self.view.all || self.view.detail {
                self.view.scroll_to(target);
                self.scroll_target = None;
            } else {
                self.view.scroll_to(self.view.scroll + distance * 0.32);
            }
        }
        if self
            .press
            .is_some_and(|(_, start)| start.elapsed() >= Duration::from_millis(160))
        {
            self.press = None;
        }
        if self.scroll_target.is_none() && self.press.is_none() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), ANIMATION);
            }
        }
    }

    pub fn paint(&mut self, _animate: bool) -> windows::core::Result<()> {
        if self.minimized {
            return Ok(());
        }
        if self.view.detail {
            self.scroll_target = None;
            self.press = None;
        }
        let now = Instant::now();
        self.view.sync_islands(self.effects.island, now);
        self.view.tick_islands(now);
        let v = &self.view;
        let selected = v.shown.get(v.selected).copied();
        let ids = v.visible_ids();
        if let Some(id) = selected {
            let game = &v.games[id];
            let custom = game.logo.as_ref().is_some_and(|path| {
                path.starts_with(self.profile.path.with_file_name("art/custom"))
            });
            let logo = custom || self.profile.scanned_logos;
            // Keep the visible covers ready for an immediate return to the grid.
            self.art.featured(&v.games, id, logo, ids);
        } else {
            self.art.request(&v.games, ids);
        }
        let scene = selected
            .filter(|_| v.detail || !v.all || v.switching())
            .map(|id| (id, v.detail));
        self.hero.update(scene, &self.art, self.effects.flight, now);
        let size = rect(0., 0., v.width, v.height);
        let (art, hero, press) = (&self.art, &self.hero, self.press);
        self.renderer.draw(size, self.scale, |canvas| {
            draw_scene(canvas, v, art, hero, press)
        })
    }

    fn key(&mut self, key: u16) -> bool {
        if self.view.gallery.blocks() {
            match VIRTUAL_KEY(key) {
                VK_ESCAPE => self.view.gallery.close(),
                VK_RETURN => self.view.gallery.submit(),
                VK_PRIOR | VK_NEXT => self.view.gallery.turn(key == VK_NEXT.0),
                _ => (),
            }
            return true;
        }
        if self.view.review.blocks() {
            let v = &mut self.view;
            match VIRTUAL_KEY(key) {
                VK_ESCAPE if !v.review.saving() => {
                    self.scanner.cancel_deep();
                    v.review.dismiss();
                    v.scan_status = None;
                    if self.scanner.pending && !self.scanner.busy {
                        self.background_scan();
                    }
                }
                VK_UP => v.review.scroll(v.width, v.height, -1),
                VK_DOWN => v.review.scroll(v.width, v.height, 1),
                _ => {}
            }
            return true;
        }
        if self.view.editor.is_some() {
            match VIRTUAL_KEY(key) {
                VK_ESCAPE => self.view.editor = None,
                VK_RETURN => self.save_editor(),
                _ => {}
            }
            return true;
        }
        if self.view.menu.is_some() && key == VK_ESCAPE.0 {
            if self.view.menu == Some(Menu::Game)
                && !matches!(self.view.page, Page::Main | Page::ChooseLaunch)
            {
                self.view.open_more(Page::Main);
                return true;
            }
            if self.view.menu == Some(Menu::Source) && self.view.group_page.is_some() {
                self.view.open_filter();
                return true;
            }
            self.view.menu = None;
            return true;
        }
        if self.view.menu.is_some() {
            return false;
        }
        if key == VK_F6.0 && !self.view.detail {
            self.update(true);
            return true;
        }
        if key == VK_F5.0 {
            self.scan();
            return true;
        }
        if self.view.detail {
            match VIRTUAL_KEY(key) {
                VK_ESCAPE | VK_BACK => self.view.back(),
                VK_LEFT => self.adjacent(false),
                VK_RIGHT => self.adjacent(true),
                VK_RETURN | VK_SPACE => self.play(),
                _ => return false,
            }
            return true;
        }
        if !self.view.all && matches!(VIRTUAL_KEY(key), VK_RETURN | VK_SPACE) && !self.view.focused
        {
            self.play();
            return true;
        }
        let v = &mut self.view;
        v.clear_pointer();
        let cols = v.columns as isize;
        match VIRTUAL_KEY(key) {
            VK_ESCAPE => {
                if v.all && v.query.is_empty() {
                    self.scroll_target = None;
                    v.toggle_layout(self.effects.island, Instant::now());
                    return true;
                }
                v.query.clear();
                v.focused = false;
                v.filter();
            }
            VK_TAB => {
                v.focused = !v.focused;
            }
            VK_RETURN if v.all => v.open_detail(v.selected),
            VK_RETURN => v.focused = false,
            VK_DOWN if v.focused => {
                v.focused = false;
                v.reveal();
            }
            VK_LEFT if !v.focused => v.move_by(-1),
            VK_RIGHT if !v.focused => v.move_by(1),
            VK_UP if !v.all => v.focused = true,
            VK_DOWN if !v.all => v.toggle_layout(self.effects.island, Instant::now()),
            VK_UP if !v.focused => v.move_by(-cols),
            VK_DOWN => v.move_by(cols),
            VK_PRIOR | VK_NEXT => {
                v.focused = false;
                let n = (v.range().len() as isize - cols).max(cols);
                v.move_by(if key == VK_PRIOR.0 { -n } else { n });
            }
            VK_HOME | VK_END if !v.focused => {
                v.selected = if key == VK_HOME.0 {
                    0
                } else {
                    v.shown.len().saturating_sub(1)
                };
                v.reveal();
            }
            _ => return false,
        }
        true
    }

    fn character(&mut self, unit: u16) -> bool {
        if self.view.gallery.blocks() {
            self.view.gallery.character(unit);
            return true;
        }
        if self.view.review.blocks() {
            return false;
        }
        let v = &mut self.view;
        if let Some(edit) = &mut v.editor {
            match unit {
                1 => edit.select_all = true,
                8 => {
                    if edit.select_all {
                        edit.text.clear();
                    } else {
                        edit.text.pop();
                    }
                    edit.select_all = false;
                }
                0..=31 | 127 => return false,
                0xd800..=0xdbff => {
                    self.high_surrogate = Some(unit);
                    return false;
                }
                _ => {
                    if edit.select_all {
                        edit.text.clear();
                        edit.select_all = false;
                    }
                    if edit.text.chars().count() < if edit.collection { 32 } else { 64 } {
                        if let Some(hi) = self.high_surrogate.take() {
                            edit.text.push_str(&String::from_utf16_lossy(&[hi, unit]));
                        } else {
                            edit.text.push_str(&String::from_utf16_lossy(&[unit]));
                        }
                    }
                }
            }
            return true;
        }
        if v.menu == Some(Menu::Game) && v.page == Page::ChooseLaunch {
            let item = match char::from_u32(unit.into()) {
                Some('d' | 'D') => 1,
                Some('l' | 'L') => 2,
                _ => return false,
            };
            v.menu = None;
            self.game_action(item);
            return true;
        }
        if v.menu.is_some() {
            return false;
        }
        if unit == 32 && !v.focused && !v.all {
            return false;
        }
        if v.detail {
            if unit != 6 {
                return false;
            }
            v.back();
        }
        match unit {
            6 => {
                v.focused = true;
                return true;
            }
            8 => {
                v.query.pop();
            }
            0..=31 | 127 => return false,
            0xd800..=0xdbff => {
                self.high_surrogate = Some(unit);
                return false;
            }
            _ => {
                if v.query.chars().count() >= 128 {
                    return false;
                }
                let text = if let Some(hi) = self.high_surrogate.take() {
                    String::from_utf16_lossy(&[hi, unit])
                } else {
                    String::from_utf16_lossy(&[unit])
                };
                v.query.push_str(&text);
            }
        }
        v.focused = true;
        v.filter();
        true
    }

    fn click(&mut self, x: f32, y: f32) {
        if self.view.gallery.blocks() {
            self.view
                .gallery
                .click(self.view.width, self.view.height, x, y);
            return;
        }
        let v = &mut self.view;
        if v.review.blocks() {
            match v.review.click(v.width, v.height, x, y) {
                Action::Cancel => {
                    self.scanner.cancel_deep();
                    v.review.dismiss();
                    v.scan_status = None;
                    if self.scanner.pending && !self.scanner.busy {
                        self.background_scan();
                    }
                }
                Action::Choose(i) => {
                    if let Some(path) = self.choose_file(FileChoice::Scan) {
                        self.view.review.replace(i, path);
                    }
                }
                Action::Save(selected) => {
                    self.scanner
                        .commit(self.profile.clone(), selected, v.review.skipped)
                }
                Action::None => {}
            }
            return;
        }
        if v.editor.is_some() {
            let r = v.editor_rect();
            let save = rect(r.right() - 128., r.bottom() - 56., 104., 36.);
            if save.contains(x, y) {
                self.save_editor();
            } else if save.offset(-112., 0.).contains(x, y) {
                v.editor = None;
            }
            return;
        }
        if let Some(menu) = v.menu {
            let item = v.menu_item(x, y);
            if item.is_none() && v.menu_rect(menu).contains(x, y) {
                return;
            }
            v.menu = None;
            if matches!(menu, Menu::Library | Menu::Add) && item.is_none() {
                let (field, add) = v.header_controls();
                if field.contains(x, y) {
                    v.focused = true;
                } else if add.contains(x, y) && menu != Menu::Add {
                    v.menu = Some(Menu::Add);
                } else if v.scan.contains(x, y) && menu != Menu::Library {
                    v.menu = Some(Menu::Library);
                }
                return;
            }
            match (menu, item) {
                (Menu::Add, Some(0)) => self.add_game(),
                (Menu::Add, Some(3)) => self.choose_deep_scan(),
                (Menu::Add, Some(2)) => self.start_scan(true, true),
                (Menu::Add, Some(1)) | (Menu::Library, Some(0)) => self.scan(),
                (Menu::Library, Some(1)) => self.open_gallery(None),
                (Menu::Library, Some(2)) => self.update(true),
                (Menu::Source, None) if v.view_button().contains(x, y) => {
                    self.scroll_target = None;
                    v.toggle_layout(self.effects.island, Instant::now());
                }
                (Menu::Source, Some(i)) => {
                    self.scroll_target = None;
                    if let Some(page) = v.group_page {
                        if i == 0 {
                            v.open_filter();
                            return;
                        }
                        if i == 7 {
                            v.show_groups(page + 6);
                            return;
                        }
                        let Some(group) = v.groups.get(page + i - 1).cloned() else {
                            return;
                        };
                        v.source = "Collection";
                        v.group = Some(group);
                    } else if i == 7 {
                        v.show_groups(0);
                        return;
                    } else {
                        v.source = menu.items()[i];
                        v.group = None;
                    }
                    v.filter();
                }
                (Menu::Game, Some(i)) => self.game_action(i),
                _ => {}
            }
            return;
        }
        if !v.detail && v.view_button().contains(x, y) {
            self.scroll_target = None;
            v.toggle_layout(self.effects.island, Instant::now());
            return;
        }
        if v.switching() && y >= v.library.bottom() {
            return;
        }
        if v.menu_panel(Menu::Source)
            .is_some_and(|p| p.bounds.contains(x, y))
        {
            if v.source_button().contains(x, y) {
                v.open_filter();
            }
            return;
        }
        if v.menu_panel(Menu::Game)
            .is_some_and(|panel| panel.bounds.contains(x, y))
        {
            if v.more_button().contains(x, y) {
                v.open_more(Page::Main);
            }
            return;
        }
        if !v.detail {
            if v.island
                .panel(v.scan, v.menu_rect(Menu::Library))
                .is_some_and(|p| p.bounds.contains(x, y))
            {
                if v.scan.contains(x, y) {
                    v.menu = Some(Menu::Library);
                }
                return;
            }
            let (field, add) = v.header_controls();
            v.focused = field.contains(x, y);
            if v.menu_panel(Menu::Add)
                .is_some_and(|p| p.bounds.contains(x, y))
            {
                if add.contains(x, y) {
                    v.menu = Some(Menu::Add);
                }
                return;
            }
            if v.update.contains(x, y)
                && v.update_label
                    .as_deref()
                    .is_some_and(|s| !matches!(s, "Up to date" | "Checking…"))
            {
                self.update(false);
                return;
            }
            if v.scan.contains(x, y) {
                v.menu = Some(Menu::Library);
                return;
            }
            if add.contains(x, y) {
                v.menu = Some(Menu::Add);
                return;
            }
            if v.focused && x > field.right() - 34. {
                v.query.clear();
                v.filter();
                return;
            }
            if v.library.contains(x, y) || v.favorite.contains(x, y) {
                v.favorites = v.favorite.contains(x, y);
                v.filter();
                v.show_all(false);
                return;
            }

            if v.source_button().contains(x, y) {
                v.open_filter();
                return;
            }
            if let Some(index) = v.hit(x, y) {
                if v.all {
                    v.open_detail(index);
                } else {
                    v.selected = index;
                    v.reveal();
                    v.error = None;
                }
                return;
            }
        }
        if v.detail && v.back_button().contains(x, y) {
            v.back();
        } else if v.adjacent(false).contains(x, y) {
            self.adjacent(false);
        } else if v.adjacent(true).contains(x, y) {
            self.adjacent(true);
        } else if (v.detail || !v.all) && !v.shown.is_empty() {
            if v.heart_button().contains(x, y) {
                self.favorite();
            } else if v.play_button().contains(x, y) {
                self.play();
            } else if v.more_button().contains(x, y) {
                v.open_more(Page::Main);
            }
        }
    }

    fn save_editor(&mut self) {
        let Some(edit) = self.view.editor.take() else {
            return;
        };
        let action = if edit.collection {
            Management::Collection(edit.text)
        } else {
            Management::Rename(edit.text)
        };
        self.manage(edit.id, Change::Manage(action));
    }
    fn manage(&mut self, id: usize, change: Change) {
        self.save_change(id, change, Edit::Reload(id, None));
    }
    fn save_change(&mut self, id: usize, change: Change, edit: Edit) {
        self.view.error = None;
        if self.session.as_ref().is_some_and(|s| s.id == id)
            || self.writer.busy()
            || self.closing
            || self.updater.as_ref().is_some_and(|u| u.installing())
        {
            self.view.error = Some("Finish the game or pending save first.".into());
            return;
        }
        if let Err(e) = self
            .writer
            .submit(self.view.games[id].id.clone(), change, edit)
        {
            self.view.error = Some(e.to_string());
        }
    }
    fn game_action(&mut self, i: usize) {
        let v = &mut self.view;
        let Some(&id) = v.shown.get(v.selected) else {
            return;
        };
        let g = &v.games[id];
        let i = if v.page == Page::Launch {
            v.launch_action(i)
        } else {
            i
        };
        let action = match (v.page, i) {
            (Page::ChooseLaunch, _) => {
                if g.publisher_game().is_some()
                    || g.steam.is_some()
                    || g.epic.is_some()
                    || self.session.is_some()
                {
                    return;
                }
                let choice = match i {
                    1 => library::Trial::Direct,
                    2 if g.nearby.is_some() => library::Trial::Launcher(g.nearby.clone().unwrap()),
                    2 | 3 if i == 2 || g.nearby.is_some() => {
                        let Some(path) = self.choose_file(FileChoice::Launcher) else {
                            self.view.open_more(Page::ChooseLaunch);
                            return;
                        };
                        library::Trial::Launcher(path)
                    }
                    _ => return,
                };
                self.view.games[id].trial = Some(choice);
                self.play();
                return;
            }
            (Page::Main, 0 | 1) => {
                v.editor = Some(Editor {
                    id,
                    collection: i == 1,
                    select_all: true,
                    text: if i == 1 {
                        g.collection.clone().unwrap_or_default()
                    } else {
                        g.title.clone()
                    },
                });
                return;
            }
            (Page::Main, 2) => return v.open_more(Page::Artwork),
            (Page::Main, 3) => {
                if g.steam.is_some() || g.epic.is_some() {
                    v.error = Some("Launch settings are managed by the store.".into());
                    return;
                }
                return v.open_more(Page::Launch);
            }
            (Page::Main, 4) => return self.open_folder(),
            (Page::Main, 5) => Management::Hide(!g.hidden && !g.removed),
            (Page::Main, 6) => {
                let prompt=HSTRING::from(format!("Remove {} from your library?\n\nGame files, artwork and playtime will be kept. Restore it from the Removed filter.",g.title));
                if unsafe {
                    MessageBoxW(
                        Some(self.hwnd),
                        &prompt,
                        TITLE,
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    )
                } != IDYES
                {
                    return;
                }
                Management::Remove
            }
            (_, 0) => return v.open_more(Page::Main),
            (Page::Artwork, 5) => return self.open_gallery(Some(id)),
            (Page::Artwork, 1) => return self.find_artwork(id),
            (Page::Artwork, 2..=4) => {
                let kind = [Kind::Cover, Kind::Hero, Kind::Logo][i - 2];
                if let Some(path) = self.choose_file(FileChoice::Artwork) {
                    self.manage(id, Change::Artwork { kind, path });
                }
                return;
            }
            (Page::Launch, 1 | 2) => Management::Direct(i == 2),
            (Page::Launch, 3 | 4) => {
                let Some(path) = self.choose_file(if i == 3 {
                    FileChoice::Launcher
                } else {
                    FileChoice::Watch
                }) else {
                    return;
                };
                if i == 3 {
                    Management::Launcher(path)
                } else {
                    Management::Watch(path)
                }
            }
            (Page::Launch, 5) => Management::ResetWatch,
            (Page::Launch, 6) if v.managed_launch() => Management::AutoStart(!g.auto_start),
            (Page::Launch, 6) => return self.probe_launch(id, true),
            (Page::Launch, 7) if v.managed_launch() => Management::AutoClose(!g.auto_close),
            _ => return,
        };
        let v = &mut self.view;
        let g = &v.games[id];
        if v.page == Page::Launch
            && !v.managed_launch()
            && g.file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            let trial = match &action {
                Management::Direct(true) => Some(library::Trial::Direct),
                Management::Launcher(path) => Some(library::Trial::Launcher(path.clone())),
                _ => None,
            };
            if trial.is_some() {
                if self.session.is_none() {
                    v.games[id].trial = trial;
                    v.error =
                        Some("Ready to try on next Play · Saved after a successful launch".into());
                } else {
                    v.error = Some("Finish the game first.".into());
                }
                return;
            }
        }
        self.manage(id, Change::Manage(action));
    }
    fn open_gallery(&mut self, id: Option<usize>) {
        let game = id.map(|id| {
            let g = &self.view.games[id];
            (
                id,
                g.title.clone(),
                [
                    g.image.is_some(),
                    g.hero.is_some(),
                    g.logo.is_some(),
                    g.icon.is_some(),
                ],
            )
        });
        self.view.clear_pointer();
        self.view.focused = false;
        self.scroll_target = None;
        self.view.error = None;
        let handle = self.hwnd.0 as isize;
        self.view.gallery.begin(
            self.profile.path.with_file_name("art/native"),
            game,
            move || unsafe {
                let _ = PostMessageW(Some(HWND(handle as *mut _)), IMAGES, WPARAM(1), LPARAM(0));
            },
        );
    }
    fn find_artwork(&mut self, id: usize) {
        if self.finding {
            return;
        }
        let g = &self.view.games[id];
        let source = Source {
            file: g.file.clone(),
            steam: g.steam.clone(),
            epic: g.epic.clone(),
            title: g.title.clone(),
        };
        let linked = [g.image.clone(), g.hero.clone(), g.logo.clone()];
        let cache = self.profile.path.with_file_name("art/native");
        let handle = self.hwnd.0 as isize;
        self.finding = true;
        self.view.error = None;
        self.view.scan_status = Some("Looking for artwork…".into());
        std::thread::spawn(move || {
            let mut found = 0;
            for (kind, path) in [Kind::Cover, Kind::Hero, Kind::Logo]
                .into_iter()
                .zip(linked)
            {
                if path.is_some_and(|p| crate::artwork::decode(&p, 128).is_some()) {
                    continue;
                }
                if source.refresh(kind, &cache).is_some() {
                    found += 1;
                }
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(handle as *mut _)),
                    ART_FOUND,
                    WPARAM(found),
                    LPARAM(0),
                );
            }
        });
    }

    fn open_folder(&mut self) {
        let Some(&id) = self.view.shown.get(self.view.selected) else {
            return;
        };
        let file = &self.view.games[id].file;
        let folder = if file.is_dir() {
            file.as_path()
        } else {
            file.parent().unwrap_or(file)
        };
        let result = unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(
                Some(self.hwnd),
                w!("open"),
                &HSTRING::from(folder.as_os_str()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize <= 32 {
            self.view.error = Some("Could not open game folder.".into());
        }
    }

    fn choose_file(&self, choice: FileChoice) -> Option<PathBuf> {
        let mut name = vec![0u16; 32768];
        let mut dialog = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: self.hwnd,
            lpstrFile: PWSTR(name.as_mut_ptr()),
            nMaxFile: name.len() as u32,
            lpstrTitle: match choice {
                FileChoice::Artwork => w!("Choose artwork"),
                FileChoice::Game => w!("Add a game"),
                FileChoice::Launcher => w!("Choose launcher"),
                FileChoice::Watch => w!("Choose game executable to track"),
                FileChoice::Scan => w!("Choose EXE for direct launch"),
            },
            lpstrFilter: match choice {
                FileChoice::Artwork => w!("Images\0*.png;*.jpg;*.jpeg;*.webp;*.bmp\0\0"),
                FileChoice::Watch | FileChoice::Scan => w!("Executable\0*.exe\0\0"),
                _ => w!("Programs and shortcuts\0*.exe;*.lnk\0\0"),
            },
            Flags: OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_NOCHANGEDIR
                | OFN_DONTADDTORECENT
                | OFN_NODEREFERENCELINKS,
            ..Default::default()
        };
        if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
            return None;
        }
        let length = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        Some(PathBuf::from(String::from_utf16_lossy(&name[..length])))
    }

    fn add_game(&mut self) {
        self.view.error = None;
        let Some(file) = self.choose_file(FileChoice::Game) else {
            return;
        };
        if !file
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe") || s.eq_ignore_ascii_case("lnk"))
        {
            self.view.error = Some("Choose an executable or shortcut.".into());
            return;
        }
        let title = library::local_title(&file)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                file.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            });
        if self.writer.busy() {
            self.view.error = Some("A library change is being saved.".into());
            return;
        }
        let result = (|| -> std::io::Result<()> {
            let id = crate::profile::new_id()?;
            let record = serde_json::json!({"id":id,"file":file,"title":title});
            let game = library::Game::from_record(&record)
                .ok_or_else(|| std::io::Error::other("Invalid game"))?;
            self.writer
                .submit(id, Change::Add(record), Edit::Add(Box::new(game)))
        })();
        if let Err(e) = result {
            self.view.error = Some(e.to_string());
        }
    }

    fn adjacent(&mut self, forward: bool) {
        if !self.view.all && !self.view.detail {
            self.view.wheel_row(
                if forward { 120. } else { -120. },
                self.effects.scroll,
                Instant::now(),
            );
            return;
        }
        let i = self.view.selected;
        let next = if forward {
            i.checked_add(1)
        } else {
            i.checked_sub(1)
        };
        if let Some(next) = next {
            if self.view.detail && next < self.view.shown.len() {
                if self.effects.flight {
                    self.hero.navigate(forward, &self.art);
                }
                self.view.open_detail(next);
            } else if next < self.view.shown.len() {
                self.view.selected = next;
                self.view.reveal();
                self.view.error = None;
            }
        }
    }

    fn update(&mut self, check_only: bool) {
        let Some(updater) = self.updater.as_mut() else {
            return;
        };
        if self.session.is_some() || self.scanner.busy || self.writer.busy() {
            self.view.error = Some("Finish the game or scan before updating".into());
            return;
        }
        self.view.error = None;
        if check_only {
            updater.check();
        } else if let Some(label) = self.view.update_label.as_deref() {
            if updater.ready_to_install()
                && unsafe {
                    MessageBoxW(
                        Some(self.hwnd),
                        w!("Install the update and restart Luma?"),
                        TITLE,
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    )
                } != IDYES
            {
                return;
            }
            updater.activate(label);
        }
        self.view.update_label = Some(updater.label());
    }

    fn choose_deep_scan(&mut self) {
        if self.session.is_some()
            || self.scanner.busy
            || self.updater.as_ref().is_some_and(|u| u.installing())
        {
            self.view.error = Some("Finish the current game, scan or update first.".into());
            return;
        }
        let pick = || -> windows::core::Result<PathBuf> {
            use windows::Win32::UI::Shell::*;
            unsafe {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                dialog.SetOptions(
                    dialog.GetOptions()?
                        | FOS_PICKFOLDERS
                        | FOS_FORCEFILESYSTEM
                        | FOS_PATHMUSTEXIST
                        | FOS_DONTADDTORECENT
                        | FOS_NOCHANGEDIR,
                )?;
                dialog.SetTitle(w!("Deep scan — Choose a drive or folder"))?;
                dialog.SetOkButtonLabel(w!("Scan"))?;
                dialog.Show(Some(self.hwnd))?;
                let raw = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = raw.to_string();
                CoTaskMemFree(Some(raw.0.cast()));
                Ok(PathBuf::from(path?))
            }
        };
        match pick() {
            Ok(path) => {
                self.view.clear_pointer();
                self.scroll_target = None;
                self.view.error = None;
                self.view.scan_status = None;
                self.view.review.begin(false);
                self.view.review.deep = Some(luma_native::Progress {
                    current: path.clone(),
                    ..Default::default()
                });
                self.scanner.deep_scan(self.profile.clone(), path);
            }
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => (),
            Err(_) => self.view.error = Some("Could not select a drive or folder.".into()),
        }
    }
    fn scan(&mut self) {
        self.start_scan(true, false);
    }
    fn background_scan(&mut self) {
        self.start_scan(false, false);
    }
    fn start_scan(&mut self, manual: bool, skipped: bool) {
        if self.updater.as_ref().is_some_and(|u| u.installing()) {
            return;
        }
        if manual
            && self.scanner.busy
            && !self.scanner.scanning_deep()
            && !self.scanner.saving
            && self.scanner.reviewing == skipped
            && self.session.is_none()
        {
            self.view.review.begin(skipped);
            self.view.error = None;
            return;
        }
        if self.session.is_some() || self.view.review.active() || self.scanner.busy {
            if manual {
                self.view.error = Some("Finish the game or current scan first.".into());
            } else {
                self.scanner.pending = true;
            }
            return;
        }
        if manual {
            self.view.menu = None;
            self.view.clear_pointer();
            self.scroll_target = None;
            self.view.error = None;
            self.view.review.begin(skipped);
        }
        self.view.scan_status = Some("Scanning libraries…".into());
        self.scanner.start(self.profile.clone(), skipped);
    }
    fn scan_finished(&mut self) {
        if self.view.review.active() && self.scanner.scanning_deep() {
            self.view.review.deep = self.scanner.progress();
        }
        let Some(result) = self.scanner.result() else {
            return;
        };
        match result {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted && !self.view.review.active() => {
            }
            Ok(Outcome::Preview(rows, warning, availability)) => {
                for game in &mut self.view.games {
                    if let Some((path, installed)) = availability.get(&game.id) {
                        if game.file == *path {
                            game.installed = *installed;
                        }
                    }
                }
                if self.view.review.active() {
                    self.view.review.ready(rows, warning);
                    self.view.scan_status = None;
                } else {
                    let count = rows.iter().filter(|r| r.available()).count();
                    self.view.scan_status = Some(if count > 0 {
                        format!("{count} games found  ·  F5 to review")
                    } else {
                        "Library up to date".into()
                    });
                }
            }
            Ok(Outcome::Saved(changes)) => {
                self.view.review.dismiss();
                let (added, moved) = (changes.added.len(), changes.moved.len());
                self.view.scan_status = Some(if added == 0 && moved == 0 {
                    "Library up to date".into()
                } else {
                    format!("{added} added   ·   {moved} paths updated")
                });
                let status: std::collections::HashMap<_, _> = changes
                    .availability
                    .into_iter()
                    .map(|(id, path, installed)| (id, (path, installed)))
                    .collect();
                for game in &mut self.view.games {
                    if let Some((path, installed)) = status.get(&game.id) {
                        if path == &game.file {
                            game.installed = *installed;
                        }
                    }
                }
                if changes.reviewing {
                    let v = &mut self.view;
                    v.query.clear();
                    v.favorites = false;
                    v.group = None;
                    v.source = "Removed";
                    v.scan_status =
                        Some(format!("{added} skipped games found. Use More to restore."));
                    v.filter();
                }
                if added > 0 || moved > 0 {
                    let v = &mut self.view;
                    let paths: std::collections::HashMap<_, _> =
                        changes.moved.into_iter().collect();
                    for game in &mut v.games {
                        if let Some(file) = paths.get(&game.id) {
                            game.file = file.clone();
                            game.installed = true;
                        }
                    }
                    v.games.extend(changes.added);
                    v.refresh_after_scan();
                    self.art.clear();
                }
            }
            Err(error) => {
                self.view.scan_status = None;
                if self.view.review.active() {
                    self.view.review.fail(error.to_string());
                } else {
                    self.view.error = Some(format!("Scan failed: {error}"));
                }
            }
        }
        if self.scanner.pending && !self.closing && !self.view.review.active() {
            self.background_scan();
        }
    }

    fn favorite(&mut self) {
        let Some(&id) = self.view.shown.get(self.view.selected) else {
            return;
        };
        if self.writer.busy() {
            self.view.error = Some("A library change is being saved.".into());
            return;
        }
        let game = &self.view.games[id];
        let favorite = !game.favorite;
        if let Err(e) = self.writer.submit(
            game.id.clone(),
            Change::Favorite(favorite),
            Edit::Favorite(id, favorite),
        ) {
            self.view.error = Some(e.to_string());
        }
    }

    fn saved(&mut self) {
        while let Some((edit, result)) = self.writer.result() {
            self.view.error = result
                .as_ref()
                .err()
                .map(|e| format!("Could not save: {e}"));
            if result.is_err() {
                self.closing = false;
                if self.minimized {
                    self.restore();
                }
            }
            match edit {
                Edit::Add(game) if result.is_ok() => {
                    self.view.games.push(*game);
                    self.view.query.clear();
                    self.view.favorites = false;
                    self.view.source = "All games";
                    self.view.group = None;
                    self.view.show_all(false);
                    self.view.filter();
                    if let Some(index) = self.view.shown.len().checked_sub(1) {
                        self.view.selected = index;
                        self.view.reveal();
                    }
                }
                Edit::Probe(id, file, retry, nearby) => {
                    let Some(old) = self.view.games.get_mut(id) else {
                        continue;
                    };
                    if old.file != file {
                        continue;
                    }
                    old.nearby = nearby;
                    if !self.closing
                        && !self.view.close_prompt.blocks()
                        && self.session.is_none()
                        && self.view.shown.get(self.view.selected) == Some(&id)
                        && self.view.menu.is_none()
                    {
                        if retry || (old.nearby.is_some() && !old.portable) {
                            self.view.open_more(Page::ChooseLaunch);
                        } else {
                            old.trial = Some(library::Trial::Direct);
                            self.play();
                        }
                    }
                }
                Edit::Reload(id, Some(game)) if result.is_ok() => {
                    let old = &self.view.games[id];
                    let images_changed = old.icon != game.icon
                        || old.image != game.image
                        || old.hero != game.hero
                        || old.logo != game.logo
                        || old.title != game.title;
                    let filter_changed = old.hidden != game.hidden
                        || old.removed != game.removed
                        || old.title != game.title
                        || old.collection != game.collection;
                    self.view.games[id] = *game;
                    if filter_changed {
                        self.view.refresh_after_scan();
                    }
                    if images_changed {
                        self.art.clear();
                    }
                }
                Edit::Favorite(id, favorite) if result.is_ok() => {
                    self.view.games[id].favorite = favorite;
                    self.view.heart.trigger(id, Instant::now());
                    if self.view.favorites && !self.view.detail {
                        self.view.refresh_after_scan();
                    }
                }
                Edit::Playtime(id, started) => {
                    if let Some(session) = self.session.as_mut() {
                        session.acknowledge(result.is_ok());
                        self.view.elapsed = session.unsaved();
                        if let Ok(total) = result {
                            self.view.games[id].play_ms = total;
                            self.view.games[id].recent = self.view.games[id].recent.max(started);
                            self.checkpoint();
                        }
                    }
                }
                _ => {}
            }
        }
        if self.closing {
            self.close();
        }
    }

    fn probe_launch(&mut self, id: usize, retry: bool) {
        if self.writer.busy() || self.session.is_some() {
            self.view.error = Some("Finish the game or pending save first.".into());
            return;
        }
        if let Err(e) = self
            .writer
            .probe(id, self.view.games[id].file.clone(), retry)
        {
            self.view.error = Some(e.to_string());
        }
    }
    fn play(&mut self) {
        if self.updater.as_ref().is_some_and(|u| u.installing()) {
            return;
        }
        let Some(&id) = self.view.shown.get(self.view.selected) else {
            return;
        };
        if let Some(s) = &self.session {
            if s.id == id && !s.playing() {
                self.end_session();
            }
            return;
        }
        self.view.error = None;
        if self.view.games[id].trial.is_none()
            && self.view.games[id].launch_route() == library::LaunchRoute::Ask
        {
            self.probe_launch(id, false);
            return;
        }
        let result = Session::start(id, &self.view.games[id]);
        let attempted = self.view.games[id].trial.take().is_some();
        match result {
            Ok(session) => {
                self.session = Some(session);
                self.view.playing = Some(id);
                self.view.waiting = true;
                unsafe {
                    SetTimer(Some(self.hwnd), TICK, 1000, None);
                }
                self.tick();
            }
            Err(e) => {
                if attempted
                    || matches!(
                        self.view.games[id].launch_route(),
                        library::LaunchRoute::Direct | library::LaunchRoute::Custom
                    )
                {
                    self.probe_launch(id, true);
                }
                self.view.error = Some(e.to_string());
            }
        }
    }

    fn tick(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Err(e) = session.tick() {
            self.view.error = Some(e.to_string());
            if !session.playing() {
                self.end_session();
            }
            if self.auto_return {
                self.restore();
            }
            return;
        }
        let started = self.view.waiting && session.playing();
        if let Some(change) = session.confirmed_choice() {
            let id = session.id;
            if let Err(e) = self.writer.submit(
                self.view.games[id].id.clone(),
                change,
                Edit::Reload(id, None),
            ) {
                self.view.error = Some(e.to_string());
            }
        }
        self.view.waiting = !session.playing();
        self.view.launch_hint = session.launch_hint();
        self.view.elapsed = session.unsaved();
        if started && !self.closing && !self.view.close_prompt.blocks() {
            // Give both phases time to be visible without delaying tracking.
            if !self.effects.island
                || self.minimized
                || unsafe { SetTimer(Some(self.hwnd), HIDE_AFTER_LAUNCH, 900, None) } == 0
            {
                self.hide(true);
            }
        }
        self.checkpoint();
    }

    fn checkpoint(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let id = session.id;
        if let Some(change @ Change::Playtime { started, .. }) = session.checkpoint() {
            if let Err(e) = self.writer.submit(
                self.view.games[id].id.clone(),
                change,
                Edit::Playtime(id, started),
            ) {
                session.acknowledge(false);
                self.closing = false;
                self.view.error = Some(e.to_string());
            }
        }
        if session.finished() {
            let retry = session.offer_retry();
            self.end_session();
            if self.view.source == "Recent" {
                self.view.refresh_after_scan();
            }
            if self.auto_return && !self.closing {
                self.restore();
            }
            if retry
                && !self.closing
                && !self.minimized
                && self.view.shown.get(self.view.selected) == Some(&id)
            {
                self.probe_launch(id, true);
            }
        }
    }

    fn cancel_auto_hide(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), HIDE_AFTER_LAUNCH);
        }
    }
    fn end_session(&mut self) {
        self.cancel_auto_hide();
        self.session = None;
        self.view.playing = None;
        self.view.waiting = false;
        self.view.launch_hint = None;
        self.view.elapsed = 0;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TICK);
        }
        if self.scanner.pending && !self.closing && !self.view.review.active() {
            self.background_scan();
        }
    }

    fn hide(&mut self, automatic: bool) {
        self.cancel_auto_hide();
        self.view.reset_island();
        self.auto_return = automatic;
        if self.tray.is_none() {
            self.tray = Tray::new(self.hwnd, self.icon).ok();
        }
        self.minimized = true;
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if self.tray.is_some() {
                    SW_HIDE
                } else {
                    SW_MINIMIZE
                },
            );
        }
        self.art.clear();
        self.renderer.reset();
        self.hero = Default::default();
        self.press = None;
        self.scroll_target = None;
    }

    fn restore(&mut self) {
        self.tray = None;
        self.auto_return = false;
        self.minimized = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    fn request_close(&mut self) {
        if self.profile.tray {
            self.hide(false);
            return;
        }
        if self.profile.ask {
            if self.minimized {
                self.restore();
            }
            self.cancel_auto_hide();
            self.view.clear_pointer();
            self.scroll_target = None;
            self.press = None;
            self.view.close_prompt.show();
            return;
        }
        self.close();
    }

    fn choose_close(&mut self, choice: Choice) {
        if choice == Choice::Exit && self.scanner.saving {
            return;
        }
        self.view.close_prompt.dismiss();
        match choice {
            Choice::Cancel => (),
            Choice::Tray => {
                self.view.close_prompt = Default::default();
                self.hide(false);
            }
            Choice::Exit => self.close(),
        }
    }

    fn close(&mut self) {
        if self.scanner.saving {
            return;
        }
        self.scanner.cancel_deep();
        self.closing = true;
        if let Some(session) = self.session.as_mut() {
            session.stop();
            self.checkpoint();
        }
        if self.writer.busy() || self.session.is_some() {
            return;
        }
        self.tray = None;
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn draw_scene(
    canvas: &Canvas,
    v: &View,
    art: &Artwork,
    hero: &crate::hero::Hero,
    press: Option<(Rect, Instant)>,
) {
    if !v.detail && (!v.all || v.switching()) && !v.shown.is_empty() {
        v.paint_background(canvas, art, hero);
        v.paint_controls(canvas, art, hero);
    }
    let flight = v.flight_card(art, hero);
    if !v.detail || (v.all && hero.detail < 1.) {
        if hero.detail > 0. {
            canvas.fill(canvas.area(), 0., rgb(0x0b0e15));
        }
        let opacity = hero.grid_alpha();
        canvas.layer(opacity, 0., || {
            v.paint_header(canvas, art);
            canvas.clip(v.card_clip());
            v.paint_cards(canvas, art, flight.map(|_| v.selected));

            if let Some(r) = v.outline().filter(|_| flight.is_none()) {
                canvas.stroke(r, 20., 2.5, rgb(0xe8deff));
            }
            canvas.unclip();
            if let Some(r) = v.thumb() {
                canvas.fill(r, 2., rgb(0x647087));
            }
        });
    }
    if let Some(origin) = flight {
        v.paint_flight(canvas, art, hero, origin);
        let controls = hero.control_alpha();
        canvas.layer(controls, 0., || v.paint_controls(canvas, art, hero));
    } else if v.detail || (v.all && hero.detail > 0.) {
        canvas.layer(hero.detail, 0., || {
            v.paint_background(canvas, art, hero);
            let controls = hero.control_alpha();
            canvas.layer(controls, 0., || v.paint_controls(canvas, art, hero));
        });
    }
    if let Some((bounds, start)) = press {
        let t = (start.elapsed().as_secs_f32() / 0.16).min(1.);
        let inset = 3. * (t * std::f32::consts::PI).sin();
        canvas.stroke(
            bounds.inset(inset, inset),
            16.,
            2.,
            rgb(0xe8deff).alpha(1. - t),
        );
    }
    v.paint_menu(canvas);
    v.paint_editor(canvas);
    v.review.paint(canvas, v.width, v.height, v.add);
    if v.gallery.blocks() {
        v.gallery
            .paint(canvas, v.width, v.height, v.scan, v.more_button());
    }
    v.close_prompt
        .paint(canvas, v.width, v.height, v.review.saving());
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let mut args = std::env::args_os().skip(1);
    let mut file =
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Luma/games.json");
    let mut benchmark = None;
    let mut output = None;
    let mut detail = None;
    let mut updated = false;
    let mut grid_mode = false;
    let mut close_preview = false;
    let mut more_preview = false;
    let mut scan_preview = false;
    let mut custom = false;
    while let Some(opt) = args.next() {
        if opt == "--close-preview" {
            close_preview = true;
            continue;
        }
        if opt == "--scan-preview" {
            scan_preview = true;
            continue;
        }
        if opt == "--more" {
            more_preview = true;
            continue;
        }
        if opt == "--grid" {
            grid_mode = true;
            continue;
        }
        if opt == "--updated" {
            updated = true;
            continue;
        }
        let path = PathBuf::from(args.next().ok_or("Missing path")?);
        match opt.to_str() {
            Some("--library") => {
                file = path;
                custom = true;
            }
            Some("--benchmark") => benchmark = Some(path),
            Some("--snapshot") => output = Some(path),
            Some("--detail") => detail = Some(path.to_string_lossy().into_owned()),
            _ => return Err("Use --library <games.json> or --snapshot <file.png>".into()),
        }
    }
    if close_preview && output.is_none() {
        return Err("Use --close-preview with --snapshot".into());
    }
    if scan_preview && (output.is_none() || more_preview) {
        return Err("Use --scan-preview with --snapshot".into());
    }
    if more_preview && (output.is_none() || grid_mode) {
        return Err("Use --more with --snapshot in library or detail view".into());
    }
    let (games, warning) = library::read_library(&file)?;
    let name = HSTRING::from(format!(
        "Local\\Luma.Native.{}",
        std::hash::BuildHasher::hash_one(
            &std::hash::BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::new(),
            file.to_string_lossy().to_lowercase()
        )
    ));
    let mutex = unsafe { windows::Win32::System::Threading::CreateMutexW(None, false, &name)? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            CloseHandle(mutex)?;
        }
        return Err("This library is already open in Luma.".into());
    }
    let mut profile = Profile::open(file);
    if output.is_some() || benchmark.is_some() {
        profile.ask = false;
        profile.tray = false;
    }
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let icon = crate::tray::icon()?;
    let hwnd = create_window(benchmark.is_some(), icon)?;
    let (width, height, scale) = size(hwnd)?;
    let renderer = Renderer::new(hwnd)?;
    let handle = hwnd.0 as isize;
    let isolated = output.is_some() || benchmark.is_some();
    let updater = if !isolated && !custom {
        crate::updater::Updater::new(
            &profile.path,
            handle,
            |handle| unsafe {
                let _ = PostMessageW(Some(HWND(handle as *mut _)), UPDATE, WPARAM(0), LPARAM(0));
            },
            updated,
        )
    } else {
        None
    };
    let scanner = Scanner::new(
        Locations::system(profile.roots.clone()),
        profile.live && !isolated,
        !isolated,
        move |changed| unsafe {
            let _ = PostMessageW(
                Some(HWND(handle as *mut _)),
                SCAN,
                WPARAM(changed as usize),
                LPARAM(0),
            );
        },
    );
    let art = Artwork::new(
        profile.path.with_file_name("art/native"),
        !isolated,
        move || unsafe {
            let _ = PostMessageW(Some(HWND(handle as *mut _)), IMAGES, WPARAM(0), LPARAM(0));
        },
    );
    let mut app = App {
        view: View::new(games, width, height),
        art,
        renderer,
        scale,
        high_surrogate: None,
        scroll_target: None,
        effects: crate::effects::Effects::new(profile.motion, benchmark.as_deref()),
        hero: Default::default(),
        press: None,
        writer: Writer::new(profile.clone(), move || unsafe {
            let _ = PostMessageW(Some(HWND(handle as *mut _)), SAVED, WPARAM(0), LPARAM(0));
        }),
        closing: false,
        profile,
        scanner,
        updater,
        hwnd,
        session: None,
        minimized: false,
        icon,
        tray: None,
        auto_return: false,
        finding: false,
    };

    app.view.update_label = app.updater.as_ref().map(|u| u.label());
    if benchmark.is_some() || grid_mode {
        app.view.show_all(true);
    }
    if app.updater.is_some() {
        unsafe {
            SetTimer(Some(hwnd), CHECK_UPDATES, 6 * 60 * 60 * 1000, None);
        }
    }
    if let Some(id) = detail {
        let index = app
            .view
            .shown
            .iter()
            .position(|&i| app.view.games[i].id == id)
            .ok_or("Game not found")?;
        app.view.open_detail(index);
    }
    if scan_preview {
        app.scan();
    } else if app.profile.auto && !isolated {
        app.background_scan();
    }
    app.view.error = warning;
    app.paint(false)?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    let mut bench = benchmark.map(|dir| crate::benchmark::Benchmark::new(dir, start, hwnd));
    if let Some(b) = bench.as_mut() {
        b.first()?;
    }
    let mut msg = MSG::default();
    loop {
        if app.art.ready() && !(scan_preview && app.scanner.busy) {
            if let Some(path) = output.take() {
                if scan_preview {
                    app.view.sync_islands(false, Instant::now());
                }
                if close_preview {
                    app.view.close_prompt.show();
                    app.view.sync_islands(false, Instant::now());
                }
                if more_preview {
                    app.view.open_more(Page::Main);
                    app.view.sync_islands(false, Instant::now());
                }
                let size = rect(0., 0., app.view.width, app.view.height);
                app.renderer.snapshot(&path, size, app.scale, |canvas| {
                    draw_scene(
                        canvas,
                        &app.view,
                        &app.art,
                        &crate::hero::Hero::still(app.view.detail),
                        None,
                    )
                })?;
                app.close();
                break;
            }
            if let Some(b) = bench.as_mut() {
                b.ready(&app)?;
            }
        }
        // Only pace live Island transitions. Drain pending input first and
        // return to blocking GetMessage as soon as the last frame settles.
        if (app.view.moving() || app.hero.moving())
            && !app.minimized
            && !app.closing
            && !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool() }
        {
            if unsafe { DwmFlush() }.is_err() {
                std::thread::sleep(Duration::from_millis(16));
            }
            app.paint(false)?;
            continue;
        }
        match unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 {
            -1 => return Err(windows::core::Error::from_thread().into()),
            0 => break,
            _ => unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            },
        }
        let mut redraw = false;
        let mut animate = false;
        let events = EVENTS.with(|q| q.take());
        for (event, w, l) in events {
            if app.closing && !matches!(event, SAVED | WM_TIMER) {
                continue;
            }
            if app.view.close_prompt.blocks() {
                let v = &mut app.view;
                let action = match event {
                    WM_LBUTTONDOWN | WM_MOUSEMOVE => v.close_prompt.pointer(
                        v.width,
                        v.height,
                        l.0 as i16 as f32 / app.scale,
                        (l.0 >> 16) as i16 as f32 / app.scale,
                        event == WM_LBUTTONDOWN,
                    ),
                    WM_KEYDOWN => v.close_prompt.key(VIRTUAL_KEY(w.0 as u16), unsafe {
                        GetKeyState(VK_SHIFT.0 as i32) < 0
                    }),
                    MOUSE_LEAVE => {
                        v.close_prompt.hover = None;
                        None
                    }
                    WM_CHAR | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => continue,
                    _ => None,
                };
                if let Some(choice) = action {
                    app.choose_close(choice);
                }
                if matches!(
                    event,
                    WM_KEYDOWN | WM_LBUTTONDOWN | WM_MOUSEMOVE | MOUSE_LEAVE
                ) {
                    redraw = !app.closing && !app.minimized;
                    continue;
                }
            }
            match event {
                WM_SIZE => {
                    let (width, height, scale) = size(hwnd)?;
                    if !app.minimized
                        && w.0 != SIZE_MINIMIZED as usize
                        && width == app.view.width
                        && height == app.view.height
                        && scale == app.scale
                    {
                        continue;
                    }
                    app.renderer.reset();

                    app.press = None;
                    app.scroll_target = None;
                    if w.0 == SIZE_MINIMIZED as usize || width == 0. || height == 0. {
                        app.minimized = true;
                        app.hero = Default::default();
                        app.art.clear();
                        continue;
                    }
                    app.minimized = false;
                    app.scale = scale;
                    app.view.resize(width, height);
                    redraw = true;
                }
                WM_PAINT => redraw = true,
                WM_LBUTTONDOWN => {
                    let x = l.0 as i16 as f32 / app.scale;
                    let y = (l.0 >> 16) as i16 as f32 / app.scale;
                    let v = &app.view;
                    let button = if v.gallery.blocks()
                        || v.review.blocks()
                        || v.editor.is_some()
                        || v.menu.is_some()
                    {
                        None
                    } else if v.detail || !v.all {
                        v.hit(x, y).map(|i| v.cover(i))
                    } else if v.favorite.contains(x, y) {
                        Some(v.favorite)
                    } else {
                        v.hit(x, y)
                            .map(|i| v.cover(i))
                            .filter(|r| r.y >= v.grid.y && r.bottom() <= v.height)
                    };
                    if let Some(r) = button {
                        app.press(r)?;
                    }
                    app.click(x, y);
                    redraw = true;
                    animate = true;
                }
                WM_MOUSEMOVE => {
                    if app.view.gallery.blocks() {
                        app.view.gallery.pointer = Some((
                            l.0 as i16 as f32 / app.scale,
                            (l.0 >> 16) as i16 as f32 / app.scale,
                        ));
                        redraw = true;
                    } else if app.view.review.blocks() {
                        app.view.review.pointer = Some((
                            l.0 as i16 as f32 / app.scale,
                            (l.0 >> 16) as i16 as f32 / app.scale,
                        ));
                        redraw = true;
                    } else if app.view.editor.is_none()
                        && (!app.view.detail || app.view.menu.is_some())
                        && !app.hero.transitioning()
                    {
                        let mut tracking = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: app.hwnd,
                            ..Default::default()
                        };
                        unsafe {
                            let _ = TrackMouseEvent(&mut tracking);
                        }
                        redraw |= app.view.pointer_move(
                            l.0 as i16 as f32 / app.scale,
                            (l.0 >> 16) as i16 as f32 / app.scale,
                        );
                    }
                }
                MOUSE_LEAVE => {
                    redraw |= app.view.hover.is_some() || app.view.menu.is_some();
                    app.view.clear_pointer();
                }
                WM_TIMER if w.0 == HIDE_AFTER_LAUNCH => {
                    app.cancel_auto_hide();
                    if !app.closing
                        && !app.minimized
                        && !app.view.close_prompt.blocks()
                        && app.session.as_ref().is_some_and(Session::playing)
                    {
                        app.hide(true);
                    }
                }
                WM_TIMER if w.0 == ANIMATION => {
                    app.animate();
                    redraw = true;
                }
                WM_TIMER if w.0 == CHECK_UPDATES => {
                    if app.session.is_none() && !app.scanner.busy {
                        if let Some(updater) = app.updater.as_mut() {
                            updater.check();
                            app.view.update_label = Some(updater.label());
                            redraw = true;
                        }
                    }
                }
                WM_TIMER => {
                    app.tick();
                    redraw = !app.minimized;
                }
                WM_CLOSE => {
                    app.request_close();
                    redraw = !app.closing && !app.minimized;
                }
                TRAY => {
                    let choice = match l.0 as u32 {
                        WM_LBUTTONUP => 1,
                        WM_RBUTTONUP => app
                            .tray
                            .as_ref()
                            .and_then(|tray| tray.menu().ok())
                            .unwrap_or(0),
                        _ => 0,
                    };
                    if choice == 1 {
                        app.restore();
                        redraw = true;
                    }
                    if choice == 2 {
                        app.close();
                    }
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    if app.view.gallery.blocks() {
                        app.view.gallery.turn(((w.0 >> 16) as i16) < 0);
                        redraw = true;
                        continue;
                    }
                    if app.view.review.blocks() {
                        let v = &mut app.view;
                        v.review
                            .scroll(v.width, v.height, -((w.0 >> 16) as i16).signum() as isize);
                        redraw = true;
                        continue;
                    }
                    if app.view.editor.is_some()
                        || app.view.detail
                        || app.hero.transitioning()
                        || app.view.switching()
                        || app.view.menu.is_some()
                    {
                        continue;
                    }
                    let delta =
                        (w.0 >> 16) as i16 as f32 * if event == WM_MOUSEHWHEEL { 1. } else { -1. };
                    if app.view.all {
                        app.scroll(delta * 1.1)?;
                    } else {
                        app.view
                            .wheel_row(delta, app.effects.scroll, Instant::now());
                    }
                    redraw = true;
                }
                WM_KEYDOWN => {
                    animate = app.key(w.0 as u16);
                    redraw |= animate;
                }
                WM_CHAR => redraw |= app.character(w.0 as u16),
                IMAGES if w.0 == 1 => {
                    match app.view.gallery.drain() {
                        Some(crate::gallery::Action::Apply(id, kind, bytes)) => {
                            app.manage(id, Change::Downloaded { kind, bytes })
                        }
                        Some(crate::gallery::Action::Key(msg)) => {
                            app.view.scan_status = Some(msg.into());
                            app.art.clear();
                        }
                        None => (),
                    }
                    redraw = true;
                }
                IMAGES => redraw |= app.art.drain(),
                ART_FOUND => {
                    app.finding = false;
                    app.art.clear();
                    app.view.scan_status = Some(if w.0 == 0 {
                        "No new artwork. Linked images kept.".into()
                    } else {
                        format!("{} artwork files found", w.0)
                    });
                    redraw = true;
                }
                SAVED => {
                    app.saved();
                    redraw = !app.closing;
                }
                UPDATE => {
                    if let Some(updater) = app.updater.as_mut() {
                        if updater
                            .finish(app.session.is_some() || app.scanner.busy || app.writer.busy())
                        {
                            app.close();
                            break;
                        }
                        app.view.update_label = Some(updater.label());
                        redraw = true;
                    }
                }
                SCAN => {
                    if w.0 == 1 {
                        app.background_scan();
                    } else {
                        app.scan_finished();
                    }
                    redraw = true;
                }
                BENCH => {
                    if let Some(b) = bench.as_mut() {
                        b.step(&mut app)?;
                    }
                }
                _ => (),
            }
        }
        if app.scanner.pending
            && !app.closing
            && !app.scanner.busy
            && app.session.is_none()
            && !app.view.review.blocks()
        {
            app.background_scan();
            redraw = true;
        }
        if redraw && !app.closing {
            app.paint(animate)?;
        }
    }
    unsafe {
        drop(app);
        CoUninitialize();
        let _ = DestroyIcon(icon);
        CloseHandle(mutex)?;
    }
    Ok(())
}
