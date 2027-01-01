//! One-shot, launcher-scoped actions for a user-initiated Play. No global input.
use luma_native::launcher::PublisherGame::{self, Silver, Waves};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        System::{Com::*, Threading::*},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
};

pub mod close;

const WAIT: u8 = 0;
const SENT: u8 = 1;
const MANUAL: u8 = 2;
const STOP: u8 = 3;
const TIMEOUT: Duration = Duration::from_secs(30);
const SILVER_ID:&str="QApplication.SilverPlaceLauncher.content_frame_.window_content_frame.HeSDKLaunchContentWidget.HeSDKLaunchContentWidget_m_gameControllerFrame.m_gameControllerWidget.m_btnsFrame.m_statusBtn";
const MAIN: &str = "launcher-button launcher-button-normal main-action-button";
const PROCESSING: &str = "launcher-button launcher-button-disabled main-action-button";
const SELECTED: &str = "launcher-sidebar-game-item is-idle is-selected";

pub struct Attempt(Arc<AtomicU8>);
impl Drop for Attempt {
    fn drop(&mut self) {
        self.0.store(STOP, Ordering::Release);
    }
}
impl Attempt {
    pub fn status(&self) -> &'static str {
        match self.0.load(Ordering::Acquire) {
            WAIT => "Checking launcher…",
            SENT => "Waiting for game · Start manually if needed",
            _ => "Continue in the official launcher",
        }
    }
    pub fn start(game: PublisherGame, launcher: PathBuf, watch: PathBuf) -> Self {
        let status = Arc::new(AtomicU8::new(WAIT));
        let state = status.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let result = with_automation(|api| {
                let title = HSTRING::from(title(game));
                while started.elapsed() < TIMEOUT && state.load(Ordering::Acquire) == WAIT {
                    thread::sleep(Duration::from_millis(350));
                    let Ok(hwnd) = (unsafe { FindWindowW(None, &title) }) else {
                        continue;
                    };
                    // Qt can register its titled window before it is shown. Wait
                    // for the real launcher, without pressing anything behind another app.
                    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                        continue;
                    }
                    if !foreground(hwnd) {
                        if started.elapsed() < Duration::from_secs(1) {
                            continue;
                        }
                        if activate_from_luma(hwnd, game, &launcher, &state).is_none() {
                            // Do not retry across a dialog or a minimized window.
                            if unsafe {
                                GetLastActivePopup(hwnd) != hwnd || IsIconic(hwnd).as_bool()
                            } {
                                return None;
                            }
                            continue;
                        }
                    }
                    let mut previous = None;
                    loop {
                        if !foreground(hwnd)
                            || started.elapsed() >= TIMEOUT
                            || state.load(Ordering::Acquire) != WAIT
                        {
                            return None;
                        }
                        let current = probe(api, hwnd, game, &launcher)?;
                        if let Some(Ready {
                            button,
                            label,
                            selected,
                        }) = &current
                        {
                            if let Some(ref last) = previous {
                                if !unsafe { api.CompareElements(last, button) }.ok()?.as_bool() {
                                    return None;
                                }
                                let action = match game {
                                    Waves => Action::Invoke(unsafe {
                                        button.GetCurrentPatternAs(UIA_InvokePatternId).ok()?
                                    }),
                                    Silver => Action::Silver(silver_point(hwnd, button, label)?),
                                };
                                if !matches!(crate::playback::game_running(&watch), Some(false)) {
                                    return None;
                                }
                                unsafe {
                                    if let Some(tab) = selected {
                                        if tab.CurrentClassName().ok()? != SELECTED
                                            || tab.CurrentName().ok()? != "Wuthering Waves"
                                            || tab.CurrentIsOffscreen().ok()?.as_bool()
                                            || !tab.CurrentIsEnabled().ok()?.as_bool()
                                        {
                                            return None;
                                        }
                                    }
                                    let expected = match game {
                                        Waves => MAIN,
                                        Silver => "GameStatusButton",
                                    };
                                    if !button.CurrentIsEnabled().ok()?.as_bool()
                                        || button.CurrentClassName().ok()? != expected
                                        || button.CurrentIsOffscreen().ok()?.as_bool()
                                        || label.CurrentIsOffscreen().ok()?.as_bool()
                                        || !label.CurrentIsEnabled().ok()?.as_bool()
                                        || label.CurrentName().ok()? != start_label(game)
                                        || !foreground(hwnd)
                                        || started.elapsed() >= TIMEOUT
                                        || state
                                            .compare_exchange(
                                                WAIT,
                                                SENT,
                                                Ordering::AcqRel,
                                                Ordering::Acquire,
                                            )
                                            .is_err()
                                    {
                                        return None;
                                    }
                                    match action {
                                        Action::Invoke(invoke) => invoke.Invoke().ok()?,
                                        Action::Silver(point) => {
                                            if silver_point(hwnd, button, label)? != point
                                                || label.CurrentName().ok()? != start_label(Silver)
                                                || !button.CurrentIsEnabled().ok()?.as_bool()
                                                || !foreground(hwnd)
                                                || state.load(Ordering::Acquire) != SENT
                                                || started.elapsed() >= TIMEOUT
                                            {
                                                return None;
                                            }
                                            silver_press(hwnd, point)?;
                                        }
                                    }
                                }
                                return Some(());
                            }
                            previous = Some(button.clone());
                        } else if previous.is_some() {
                            return None;
                        }
                        thread::sleep(Duration::from_millis(550));
                    }
                }
                None
            });
            if result.is_none() {
                state.store(MANUAL, Ordering::Release);
            }
        });
        Self(status)
    }
}

enum Action {
    Invoke(IUIAutomationInvokePattern),
    Silver(LPARAM),
}

fn label_center(button: RECT, label: RECT) -> Option<POINT> {
    if label.left < button.left
        || label.right > button.right
        || label.top < button.top
        || label.bottom > button.bottom
        || label.left >= label.right
        || label.top >= label.bottom
    {
        return None;
    }
    Some(POINT {
        x: label.left.midpoint(label.right),
        y: label.top.midpoint(label.bottom),
    })
}

fn silver_point(
    hwnd: HWND,
    button: &IUIAutomationElement,
    label: &IUIAutomationElement,
) -> Option<LPARAM> {
    unsafe {
        if button.CurrentIsOffscreen().ok()?.as_bool() || label.CurrentIsOffscreen().ok()?.as_bool()
        {
            return None;
        }
        let mut point = label_center(
            button.CurrentBoundingRectangle().ok()?,
            label.CurrentBoundingRectangle().ok()?,
        )?;
        if !uncovered(hwnd, WindowFromPoint(point)) || !ScreenToClient(hwnd, &mut point).as_bool() {
            return None;
        }
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client).ok()?;
        client_point(client, point)
    }
}

fn uncovered(hwnd: HWND, hit: HWND) -> bool {
    !hwnd.is_invalid() && hit == hwnd
}

fn client_point(client: RECT, point: POINT) -> Option<LPARAM> {
    if !(0..client.right).contains(&point.x) || !(0..client.bottom).contains(&point.y) {
        return None;
    }
    let x = i16::try_from(point.x).ok()?;
    let y = i16::try_from(point.y).ok()?;
    Some(LPARAM((y as isize) << 16 | x as isize))
}

// Qt exposes Invoke on GameStatusButton but silently ignores it. Deliver one
// press/release pair to that window only, without moving the system cursor.
fn silver_press(hwnd: HWND, point: LPARAM) -> Option<()> {
    unsafe {
        PostMessageW(Some(hwnd), WM_LBUTTONDOWN, WPARAM(1), point).ok()?;
        PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), point).ok()
    }
}

fn title(g: PublisherGame) -> &'static str {
    match g {
        Waves => "KURO GAMES",
        Silver => "Silver Palace",
    }
}
fn start_label(g: PublisherGame) -> &'static str {
    match g {
        Waves => "Start",
        Silver => "Start Game",
    }
}
fn foreground(hwnd: HWND) -> bool {
    unsafe {
        GetForegroundWindow() == hwnd
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetLastActivePopup(hwnd) == hwnd
    }
}

// A single-instance launcher may leave its existing window behind Luma.
fn activate_from_luma(
    hwnd: HWND,
    game: PublisherGame,
    launcher: &Path,
    state: &AtomicU8,
) -> Option<()> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !launcher_process(game, launcher, &process_path(pid)?)
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetLastActivePopup(hwnd) != hwnd
        {
            return None;
        }
        let active = GetForegroundWindow();
        let mut source = 0;
        GetWindowThreadProcessId(active, Some(&mut source));
        if source != std::process::id()
            || state.load(Ordering::Acquire) != WAIT
            || GetForegroundWindow() != active
            || !SetForegroundWindow(hwnd).as_bool()
        {
            return None;
        }
        foreground(hwnd).then_some(())
    }
}

fn with_automation<T>(run: impl FnOnce(&IUIAutomation2) -> Option<T>) -> Option<T> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let result = (|| {
            let api: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            api.SetConnectionTimeout(1500).ok()?;
            api.SetTransactionTimeout(2000).ok()?;
            run(&api)
        })();
        CoUninitialize();
        result
    }
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        read.ok()?;
        Some(PathBuf::from(
            String::from_utf16(&buf[..len as usize]).ok()?,
        ))
    }
}
fn launcher_process(game: PublisherGame, launcher: &Path, process: &Path) -> bool {
    let Some(dir) = process.parent() else {
        return false;
    };
    let exe = match game {
        Waves => "launcher_main.exe",
        Silver => "SilverPalaceLauncherGlobal.exe",
    };
    process
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(exe))
        && dir.file_name().and_then(|v| v.to_str()).is_some_and(|v| {
            v.split('.').count() == 4
                && v.split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
        && dir
            .parent()
            .zip(launcher.parent())
            .is_some_and(|(a, b)| luma_native::files::key(a) == luma_native::files::key(b))
}

#[derive(Default)]
struct Controls {
    loading: bool,
    selected: Option<i32>,
    button: Option<i32>,
    label: Option<i32>,
}
impl Controls {
    // None is a terminal refusal. Only an incomplete, still loading tree can be polled again.
    fn inspect(&mut self, game: PublisherGame, index: i32, node: &Node) -> Option<()> {
        let Node {
            name,
            class,
            id,
            kind,
            enabled,
        } = node;
        let lower = name.trim().to_lowercase();
        let css = class.to_ascii_lowercase();
        if *kind == UIA_ProgressBarControlTypeId
            || *kind == UIA_WindowControlTypeId
            || [
                "dialog",
                "modal",
                "update",
                "repair",
                "patching",
                "progress",
                "verification",
            ]
            .iter()
            .any(|s| css.contains(s))
            || (!lower.starts_with("https://")
                && [
                    "update",
                    "download",
                    "patch",
                    "repair",
                    "verify",
                    "install",
                    "resume",
                    "pause",
                    "retry",
                    "maintenance",
                    "sign in",
                    "log in",
                    "updating",
                    "checking",
                    "verifying",
                ]
                .iter()
                .any(|s| lower.contains(s)))
        {
            return None;
        }
        match game {
            Waves
                if class.contains("launcher-sidebar-game-item")
                    && class.contains("is-selected") =>
            {
                if class != SELECTED
                    || name != "Wuthering Waves"
                    || !enabled
                    || *kind != UIA_ButtonControlTypeId
                    || self.selected.replace(index).is_some()
                {
                    return None;
                }
            }
            // Kuro reports IsEnabled even while its web button is disabled.
            // Accept only this known intermediate state and inspect the rest of
            // the tree for update indicators before deciding to wait.
            Waves
                if class == PROCESSING
                    && matches!(name.as_str(), "Processing..." | "Processing…")
                    && *kind == UIA_ButtonControlTypeId =>
            {
                if self.loading || self.button.is_some() {
                    return None;
                }
                self.loading = true;
            }
            Waves if class.contains("main-action-button") || name == "Start" => {
                if self.loading
                    || class != MAIN
                    || name != "Start"
                    || !enabled
                    || *kind != UIA_ButtonControlTypeId
                    || self.button.replace(index).is_some()
                {
                    return None;
                }
                self.label = Some(index);
            }
            Silver if class == "GameStatusButton" || id == SILVER_ID => {
                if class != "GameStatusButton"
                    || id != SILVER_ID
                    || !enabled
                    || *kind != UIA_CustomControlTypeId
                    || self.button.replace(index).is_some()
                {
                    return None;
                }
            }
            Silver if name == "Start Game" || id.ends_with(".m_toPauseContentMainTextLabel") => {
                if id.strip_prefix(SILVER_ID) != Some(".m_toPauseContentMainTextLabel")
                    || *kind != UIA_TextControlTypeId
                    || !(name.is_empty() || (name == "Start Game" && *enabled))
                    || self.label.replace(index).is_some()
                {
                    return None;
                }
                self.loading = name.is_empty();
            }
            _ => (),
        }
        Some(())
    }
}
struct Node {
    name: String,
    class: String,
    id: String,
    kind: UIA_CONTROLTYPE_ID,
    enabled: bool,
}

struct Ready {
    button: IUIAutomationElement,
    label: IUIAutomationElement,
    selected: Option<IUIAutomationElement>,
}
fn probe(
    api: &IUIAutomation2,
    hwnd: HWND,
    game: PublisherGame,
    launcher: &Path,
) -> Option<Option<Ready>> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = process_path(pid)?;
        if !launcher_process(game, launcher, &process) {
            return None;
        }
        let root = api.ElementFromHandle(hwnd).ok()?;
        let framework = match game {
            Waves => "WPF",
            Silver => "Qt",
        };
        if root.CurrentName().ok()? != title(game)
            || !root.CurrentIsEnabled().ok()?.as_bool()
            || root.CurrentFrameworkId().ok()? != framework
            || root.CurrentProcessId().ok()? as u32 != pid
        {
            return None;
        }
        let cache = api.CreateCacheRequest().ok()?;
        for property in [
            UIA_NamePropertyId,
            UIA_ClassNamePropertyId,
            UIA_AutomationIdPropertyId,
            UIA_ControlTypePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
        ] {
            cache.AddProperty(property).ok()?;
        }
        let nodes = root
            .FindAllBuildCache(
                TreeScope_Descendants,
                &api.CreateTrueCondition().ok()?,
                &cache,
            )
            .ok()?;
        let len = nodes.Length().ok()?;
        if !(0..=512).contains(&len) {
            return None;
        }
        let mut controls = Controls::default();
        for i in 0..len {
            let el = nodes.GetElement(i).ok()?;
            if el.CachedIsOffscreen().ok()?.as_bool() {
                continue;
            }
            controls.inspect(
                game,
                i,
                &Node {
                    name: el.CachedName().ok()?.to_string(),
                    class: el.CachedClassName().ok()?.to_string(),
                    id: el.CachedAutomationId().ok()?.to_string(),
                    kind: el.CachedControlType().ok()?,
                    enabled: el.CachedIsEnabled().ok()?.as_bool(),
                },
            )?;
        }
        if controls.loading || (game == Silver && controls.label.is_none()) {
            return Some(None);
        }
        let Some(index) = controls.button else {
            return Some(None);
        };
        let button = nodes.GetElement(index).ok()?;
        let label = nodes.GetElement(controls.label?).ok()?;
        let owner = button.CurrentProcessId().ok()?;
        let selected = if game == Waves {
            let selected = nodes.GetElement(controls.selected?).ok()?;
            if selected.CurrentProcessId().ok()? != owner
                || process_path(owner as u32)?.parent()?.parent() != process.parent()
            {
                return None;
            }
            Some(selected)
        } else {
            if owner as u32 != pid || label.CurrentProcessId().ok()? != owner {
                return None;
            }
            None
        };
        let bounds = button.CurrentBoundingRectangle().ok()?;
        if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return None;
        }
        Some(Some(Ready {
            button,
            label,
            selected,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silver_requires_visible_label_inside_button_even_on_secondary_monitor() {
        let button = RECT {
            left: -500,
            top: 100,
            right: -100,
            bottom: 200,
        };
        let label = RECT {
            left: -420,
            top: 120,
            right: -200,
            bottom: 170,
        };
        assert_eq!(label_center(button, label), Some(POINT { x: -310, y: 145 }));
        assert!(label_center(
            button,
            RECT {
                right: -90,
                ..label
            }
        )
        .is_none());
        assert!(label_center(button, RECT { top: 170, ..label }).is_none());
    }

    #[test]
    fn silver_rejects_covered_or_invalid_client_points() {
        let launcher = HWND(1usize as _);
        assert!(uncovered(launcher, launcher));
        assert!(!uncovered(launcher, HWND(2usize as _)));
        assert!(!uncovered(launcher, HWND::default()));
        let client = RECT {
            right: 1620,
            bottom: 920,
            ..Default::default()
        };
        assert_eq!(
            client_point(client, POINT { x: 1417, y: 737 }),
            Some(LPARAM(737 << 16 | 1417))
        );
        assert!(client_point(client, POINT { x: -1, y: 100 }).is_none());
        assert!(client_point(client, POINT { x: 1417, y: 920 }).is_none());
    }
    fn button(name: &str, class: &str) -> Node {
        Node {
            name: name.into(),
            class: class.into(),
            id: String::new(),
            kind: UIA_ButtonControlTypeId,
            enabled: true,
        }
    }
    #[test]
    fn updates_and_conflicting_actions_abort_even_when_start_is_present() {
        for game in [Waves, Silver] {
            for text in [
                "Update",
                "Download",
                "Repair",
                "Checking files",
                "Verify",
                "Resume",
                "Install",
                "Pause",
                "Updating…",
                "Patch",
            ] {
                let mut c = Controls {
                    button: Some(0),
                    ..Default::default()
                };
                assert!(c.inspect(game, 1, &button(text, "")).is_none());
            }
            for kind in [UIA_ProgressBarControlTypeId, UIA_WindowControlTypeId] {
                assert!(Controls::default()
                    .inspect(
                        game,
                        0,
                        &Node {
                            kind,
                            ..button("", "")
                        }
                    )
                    .is_none());
            }
        }
    }
    #[test]
    fn processing_is_not_ready_and_an_update_still_aborts() {
        let mut c = Controls::default();
        c.inspect(Waves, 0, &button("Processing...", PROCESSING))
            .unwrap();
        assert!(c.loading && c.button.is_none());
        assert!(c.inspect(Waves, 1, &button("Update", "")).is_none());
        assert!(c.inspect(Waves, 2, &button("Start", MAIN)).is_none());
        assert!(Controls::default()
            .inspect(Waves, 0, &button("Unknown", PROCESSING))
            .is_none());
    }
    #[test]
    fn silver_empty_label_cannot_start_or_mask_an_update() {
        let status = |name: &str| Node {
            kind: UIA_TextControlTypeId,
            id: format!("{SILVER_ID}.m_toPauseContentMainTextLabel"),
            ..button(name, "")
        };
        let mut c = Controls::default();
        c.inspect(Silver, 0, &status("")).unwrap();
        assert!(c.loading);
        assert!(c.inspect(Silver, 1, &status("Start Game")).is_none());
        for text in ["Updating", "Download", "Check files", "Unknown"] {
            assert!(Controls::default()
                .inspect(Silver, 0, &status(text))
                .is_none());
        }
    }
    #[test]
    fn kuro_requires_idle_selection_and_unique_enabled_main_button() {
        let mut c = Controls::default();
        assert!(c.inspect(Waves, 1, &button("Other", SELECTED)).is_none());
        assert!(c
            .inspect(
                Waves,
                1,
                &button("Wuthering Waves", "launcher-sidebar-game-item is-selected")
            )
            .is_none());
        assert!(c
            .inspect(Waves, 1, &button("Wuthering Waves", SELECTED))
            .is_some());
        assert!(c.inspect(Waves, 2, &button("Play", MAIN)).is_none());
        assert!(c
            .inspect(
                Waves,
                2,
                &Node {
                    enabled: false,
                    ..button("Start", MAIN)
                }
            )
            .is_none());
        assert!(c.inspect(Waves, 2, &button("Start", MAIN)).is_some());
        assert!(c.inspect(Waves, 3, &button("Start", MAIN)).is_none());
    }
    #[test]
    fn silver_requires_the_status_widget_and_its_exact_label() {
        let mut c = Controls::default();
        let label = Node {
            kind: UIA_TextControlTypeId,
            id: format!("{SILVER_ID}.m_toPauseContentMainTextLabel"),
            ..button("Start Game", "")
        };
        assert!(c.inspect(Silver, 2, &button("Start Game", "")).is_none());
        assert!(c
            .inspect(
                Silver,
                1,
                &Node {
                    kind: UIA_CustomControlTypeId,
                    id: SILVER_ID.into(),
                    ..button("", "GameStatusButton")
                }
            )
            .is_some());
        assert!(c.inspect(Silver, 2, &label).is_some());
        assert_eq!(c.label, Some(2));
        assert!(c
            .inspect(
                Silver,
                3,
                &Node {
                    name: "Check files".into(),
                    ..label
                }
            )
            .is_none());
    }
    #[test]
    fn unrelated_launcher_directories_are_rejected() {
        let target = Path::new(r"D:\Games\KuroGames Launcher\launcher.exe");
        assert!(launcher_process(
            Waves,
            target,
            Path::new(r"D:\Games\KuroGames Launcher\3.2.0.2\launcher_main.exe")
        ));
        assert!(!launcher_process(
            Waves,
            target,
            Path::new(r"D:\Other\3.2.0.2\launcher_main.exe")
        ));
    }
    #[test]
    #[ignore = "read-only inspection of both open publisher windows"]
    fn installed_controls_read_only() {
        for (game, path) in [
            (Waves, r"D:\Games\KuroGames Launcher\launcher.exe"),
            (Silver, r"D:\Games\SilverPalaceLauncherGlobal\Launcher.exe"),
        ] {
            let ready = with_automation(|api| {
                let hwnd = unsafe { FindWindowW(None, &HSTRING::from(title(game))) }.ok()?;
                let one = probe(api, hwnd, game, Path::new(path))??.button;
                thread::sleep(Duration::from_millis(550));
                let two = probe(api, hwnd, game, Path::new(path))??.button;
                let _invoke: IUIAutomationInvokePattern =
                    unsafe { two.GetCurrentPatternAs(UIA_InvokePatternId) }.ok()?;
                Some(unsafe { api.CompareElements(&one, &two) }.ok()?.as_bool())
            });
            println!("{game:?} stable start pattern: {ready:?}");
            assert_eq!(ready, Some(true));
        }
    }
}
