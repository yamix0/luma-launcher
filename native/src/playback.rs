use crate::{
    autostart::close::Launcher,
    library::{Game, LaunchRoute, Trial},
    profile::{self, Change},
};
use std::{
    fs,
    os::windows::io::{AsRawHandle, BorrowedHandle},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        System::{
            Com::*, Diagnostics::ToolHelp::*, Registry::*, RemoteDesktop::ProcessIdToSessionId,
            Threading::*,
        },
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Process(HANDLE);
impl Process {
    // Wait on the exact process, even if Windows reuses its PID before the UI wakes.
    fn watch_exit(&self) -> Option<Arc<OnceLock<Instant>>> {
        // SAFETY: Process owns this handle for the duration of the duplication.
        let handle = unsafe { BorrowedHandle::borrow_raw(self.0 .0) }
            .try_clone_to_owned()
            .ok()?;
        let marker = Arc::new(OnceLock::new());
        let weak = Arc::downgrade(&marker);
        std::thread::Builder::new()
            .name("luma-game-exit".into())
            .spawn(move || {
                while weak.strong_count() != 0 {
                    match unsafe { WaitForSingleObject(HANDLE(handle.as_raw_handle()), 5000) } {
                        WAIT_TIMEOUT => continue,
                        WAIT_OBJECT_0 => {
                            if let Some(end) = weak.upgrade() {
                                let _ = end.set(Instant::now());
                            }
                            return;
                        }
                        _ => return,
                    }
                }
            })
            .ok()?;
        Some(marker)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn executable(file: &Path) -> Result<PathBuf> {
    if !file
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        return Ok(file.into());
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?
            .Load(&HSTRING::from(file.as_os_str()), STGM_READ)?;
        let mut target = vec![0; 32768];
        link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
        let len = target.iter().position(|&c| c == 0).unwrap_or(target.len());
        Ok(PathBuf::from(String::from_utf16(&target[..len])?))
    }
}

fn normal_path(file: &Path) -> String {
    let path = fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_lowercase()
}

fn find_process(target: &Path) -> Result<Option<Process>> {
    matching_process(target, false)
}
fn matching_process(target: &Path, unique: bool) -> Result<Option<Process>> {
    let mut found = None;
    let name = target
        .file_name()
        .ok_or("Invalid game path")?
        .to_string_lossy();
    let path = normal_path(target);
    unsafe {
        let mut session = 0;
        ProcessIdToSessionId(std::process::id(), &mut session)?;
        let snapshot = Process(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        Process32FirstW(snapshot.0, &mut entry)?;
        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
            let pid = entry.th32ProcessID;
            let mut sid = 0;
            if exe.to_lowercase() == name.to_lowercase()
                && ProcessIdToSessionId(pid, &mut sid).is_ok()
                && session == sid
            {
                if let Ok(handle) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                ) {
                    let process = Process(handle);
                    let mut buf = vec![0u16; 32768];
                    let mut n = buf.len() as u32;
                    let read = QueryFullProcessImageNameW(
                        handle,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut n,
                    )
                    .is_ok();
                    if !read && unique {
                        return Err("Cannot verify every matching process.".into());
                    }
                    if read
                        && normal_path(Path::new(&String::from_utf16_lossy(&buf[..n as usize])))
                            == path
                    {
                        if !unique {
                            return Ok(Some(process));
                        }
                        if found.replace(process).is_some() {
                            return Err(
                                "Multiple game instances detected. Exit from the game.".into()
                            );
                        }
                    }
                } else if unique {
                    return Err("Cannot verify game process. Exit from the game.".into());
                }
            }
            if let Err(e) = Process32NextW(snapshot.0, &mut entry) {
                if unique && e.code() != ERROR_NO_MORE_FILES.to_hresult() {
                    return Err(e.into());
                }
                return Ok(found);
            }
        }
    }
}

pub(crate) fn game_running(file: &Path) -> Option<bool> {
    Some(find_process(file).ok()?.is_some())
}

fn steam_running(id: &str) -> bool {
    let key = HSTRING::from(format!(r"Software\Valve\Steam\Apps\{id}"));
    let mut value = 0u32;
    let mut bytes = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("Running"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut bytes),
        ) == ERROR_SUCCESS
            && value == 1
    }
}

fn open(path: &HSTRING, dir: Option<&Path>, args: Option<&str>) -> Result<()> {
    let directory = dir.map(|d| HSTRING::from(d.as_os_str()));
    let arguments = args.map(HSTRING::from);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            path,
            arguments
                .as_ref()
                .map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
            directory
                .as_ref()
                .map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err("Windows could not open this game or launcher.".into());
    }
    Ok(())
}

enum Tracking {
    Steam(String),
    File(PathBuf, Option<Process>),
}
impl Tracking {
    fn running(&mut self) -> Result<bool> {
        match self {
            Self::Steam(id) => Ok(steam_running(id)),
            Self::File(path, current) => {
                if let Some(p) = current {
                    match unsafe { WaitForSingleObject(p.0, 0) } {
                        WAIT_TIMEOUT => return Ok(true),
                        WAIT_OBJECT_0 => *current = None,
                        _ => return Err(windows::core::Error::from_thread().into()),
                    }
                }
                *current = find_process(path)?;
                Ok(current.is_some())
            }
        }
    }
}

struct LaunchPlan {
    target: PathBuf,
    args: Option<&'static str>,
    watch: PathBuf,
}

fn publisher_plan(game: &Game) -> Option<LaunchPlan> {
    let (publisher, root) = game.publisher_game()?;
    let official = publisher.launcher(root);
    // Old profiles may point straight to the UE process, even with direct=true.
    // A separately chosen launcher still wins, but never reopen the client itself.
    let custom = game
        .launcher
        .as_ref()
        .filter(|p| luma_native::launcher::PublisherGame::identify(p).is_none());
    let target = custom.cloned().or(official).unwrap_or_default();
    let args = target
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("launcher.exe"))
        .then(|| publisher.arguments());
    let watch = game
        .watch
        .clone()
        .unwrap_or_else(|| root.join(publisher.shipping().replace('/', r"\")));
    Some(LaunchPlan {
        target,
        args,
        watch,
    })
}

fn close_candidate(game: &Game, plan: &LaunchPlan) -> Option<luma_native::launcher::PublisherGame> {
    let (publisher, root) = game.publisher_game()?;
    (game.auto_close
        && plan.target == publisher.launcher(root)?
        && plan.watch == root.join(publisher.shipping().replace('/', r"\")))
    .then_some(publisher)
}

fn check_tracking(watch: &Path, launcher: Option<&Path>) -> Result<()> {
    let name = watch
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !watch.is_absolute() || !name.ends_with(".exe") || !watch.is_file() {
        return Err("Game executable not found. Check Launch settings > Track executable.".into());
    }
    if matches!(
        name.as_str(),
        "launcher.exe"
            | "launcher_main.exe"
            | "silverpalacelauncherglobal.exe"
            | "steam.exe"
            | "epicgameslauncher.exe"
            | "hoyoplay.exe"
            | "updater.exe"
            | "uninstall.exe"
    ) {
        return Err("Select the game executable for tracking, not a launcher or utility.".into());
    }
    if let Some(path) = launcher {
        let target = executable(path)?;
        if !target.is_absolute() || !target.is_file() {
            return Err("Launcher not found. Choose another launcher.".into());
        }
        let same_file = luma_native::files::existing_id(&target)
            .zip(luma_native::files::existing_id(watch))
            .is_some_and(|(a, b)| a == b);
        if same_file || normal_path(&target) == normal_path(watch) {
            return Err("The launcher and tracked game must be different executables.".into());
        }
    }
    Ok(())
}

pub fn validate_selection(game: &Game, action: &profile::Management) -> Result<()> {
    let mut candidate = game.clone();
    match action {
        profile::Management::Launcher(p) => {
            candidate.direct = false;
            candidate.launcher = Some(p.clone());
        }
        profile::Management::Watch(p) => candidate.watch = Some(p.clone()),
        _ => return Ok(()),
    }
    if let Some(plan) = publisher_plan(&candidate) {
        return check_tracking(&plan.watch, Some(&plan.target));
    }
    let watch = executable(candidate.watch.as_deref().unwrap_or(&candidate.file))?;
    check_tracking(
        &watch,
        candidate.launcher.as_deref().filter(|_| !candidate.direct),
    )
}

fn launch(game: &Game, close: &mut Option<Launcher>) -> Result<Tracking> {
    let route = game.launch_route();
    if route == LaunchRoute::Ask {
        return Err("Choose a launch method first.".into());
    }
    if let Some(id) = &game.steam {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid Steam ID".into());
        }
        if !steam_running(id) {
            open(
                &HSTRING::from(format!("steam://rungameid/{id}")),
                None,
                None,
            )?;
        }
        return Ok(Tracking::Steam(id.clone()));
    }
    let mut target = &game.file;
    let mut automatic = None;
    let mut args = None;
    let mut watched = executable(game.watch.as_deref().unwrap_or(&game.file))?;
    let dir = game.file.parent().ok_or("Invalid game path")?;
    let publisher = publisher_plan(game);
    if let Some(plan) = &publisher {
        target = &plan.target;
        args = plan.args;
        watched = plan.watch.clone();
    }
    if route == LaunchRoute::AzurJp {
        let config = fs::read(dir.join("game-launcher-config.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let arg = "-start=azurpromilia_launcher";
        if game.watch.is_none()
            && config
                .is_some_and(|c| c["tag"] == "AZUPRO_JP" && c["params"] == serde_json::json!([arg]))
        {
            args = Some(arg);
        } else {
            automatic = Some(dir.join(r"..\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        }
    }
    if matches!(route, LaunchRoute::Custom | LaunchRoute::AzurJp) {
        target = game
            .launcher
            .as_ref()
            .or(automatic.as_ref())
            .unwrap_or(target);
    }
    let separate = publisher.is_some() || route == LaunchRoute::Custom || automatic.is_some();
    check_tracking(&watched, separate.then_some(target))?;
    let mut tracking = Tracking::File(watched, None);
    if tracking.running()? {
        return Ok(tracking);
    }
    if let Some(id) = &game.epic {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("Invalid Epic ID".into());
        }
        open(
            &HSTRING::from(format!(
                "com.epicgames.launcher://apps/{id}?action=launch&silent=true"
            )),
            None,
            None,
        )?;
    } else {
        if !target.is_absolute()
            || !target.is_file()
            || !target
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe") || s.eq_ignore_ascii_case("lnk"))
        {
            return Err("Game or launcher not found.".into());
        }
        if let Some(kind) = publisher
            .as_ref()
            .and_then(|plan| close_candidate(game, plan))
        {
            *close = Launcher::open(kind, target)?;
        } else {
            open(&HSTRING::from(target.as_os_str()), target.parent(), args)?;
        }
    }
    Ok(tracking)
}

#[derive(Default)]
struct Evidence {
    pid: u32,
    window: Option<isize>,
    visible_since: Option<Instant>,
    missing_since: Option<Instant>,
    confirmed: bool,
}
impl Evidence {
    fn observe(&mut self, pid: u32, window: Option<isize>, now: Instant) {
        self.missing_since = None;
        if self.pid != pid || self.window != window {
            self.visible_since = None;
            self.pid = pid;
            self.window = window;
        }
        if window.is_some()
            && pid != 0
            && now.duration_since(*self.visible_since.get_or_insert(now)) >= Duration::from_secs(15)
        {
            self.confirmed = true;
        }
    }
    // A bootstrap can hand off to another instance of the same game EXE.
    fn disappeared(&mut self, now: Instant) -> bool {
        self.visible_since = None;
        now.duration_since(*self.missing_since.get_or_insert(now)) >= Duration::from_secs(3)
    }
}

fn game_window(pid: u32) -> Option<isize> {
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::*;
    struct Check {
        pid: u32,
        window: Option<isize>,
        dialog: bool,
    }
    unsafe extern "system" fn visit(hwnd: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe {
            let check = &mut *(l.0 as *mut Check);
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == check.pid && IsWindowVisible(hwnd).as_bool() {
                let mut class = [0u16; 128];
                let len = GetClassNameW(hwnd, &mut class) as usize;
                let class = String::from_utf16_lossy(&class[..len]).to_ascii_lowercase();
                if class == "#32770" || class.contains("crashreport") {
                    check.dialog = true;
                } else if len > 0
                    && !class.contains("splash")
                    && !IsIconic(hwnd).as_bool()
                    && IsWindowEnabled(hwnd).as_bool()
                    && GetLastActivePopup(hwnd) == hwnd
                {
                    let mut r = RECT::default();
                    if GetClientRect(hwnd, &mut r).is_ok() && r.right >= 320 && r.bottom >= 180 {
                        check.window.get_or_insert(hwnd.0 as isize);
                    }
                }
            }
            true.into()
        }
    }
    let mut check = Check {
        pid,
        window: None,
        dialog: false,
    };
    unsafe {
        EnumWindows(Some(visit), LPARAM(&mut check as *mut Check as isize)).ok()?;
        check.window.filter(|_| !check.dialog)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StopState {
    #[default]
    Unavailable,
    Ready,
    Closing,
    CanForce,
    Quitting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub pid: u32,
    born: u64,
}
impl Identity {
    fn read(process: &Process) -> Option<Self> {
        unsafe {
            if WaitForSingleObject(process.0, 0) != WAIT_TIMEOUT {
                return None;
            }
            let pid = GetProcessId(process.0);
            if pid == 0 || pid == std::process::id() {
                return None;
            }
            let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
            GetProcessTimes(process.0, &mut start, &mut end, &mut kernel, &mut user).ok()?;
            let born = ((start.dwHighDateTime as u64) << 32) | start.dwLowDateTime as u64;
            Some(Self { pid, born })
        }
    }
}

struct Control {
    identity: Identity,
    window: isize,
    file: luma_native::files::FileId,
    requested: Option<Instant>,
    quitting: bool,
}
impl Control {
    fn capture(process: &Process, path: &Path, window: isize, launched_at: u64) -> Option<Self> {
        let identity = Identity::read(process)?;
        if identity.born < launched_at || window == 0 {
            return None;
        }
        let path = normal_path(path);
        if let Some(dir) = std::env::var_os("SystemRoot") {
            if Path::new(&path).starts_with(normal_path(Path::new(&dir))) {
                return None;
            }
        }
        Some(Self {
            identity,
            window,
            file: luma_native::files::existing_id(Path::new(&path))?,
            requested: None,
            quitting: false,
        })
    }
    fn state(&self, now: Instant) -> StopState {
        match self.requested {
            _ if self.quitting => StopState::Quitting,
            None => StopState::Ready,
            Some(at) if now.saturating_duration_since(at) >= Duration::from_secs(6) => {
                StopState::CanForce
            }
            Some(_) => StopState::Closing,
        }
    }
}

pub struct Session {
    expected_file: Option<luma_native::files::FileId>,
    control: Option<Control>,
    launched_at: u64,
    trial: Option<Trial>,
    evidence: Evidence,
    local: bool,
    direct_watch: bool,
    pub id: usize,
    tracking: Tracking,
    auto: Option<crate::autostart::Attempt>,
    close: Option<Launcher>,
    requested: Instant,
    started: Option<(u64, Instant)>,
    exit_at: Option<Arc<OnceLock<Instant>>>,
    saved: u64,
    stopped: Option<u64>,
    pending: Option<u64>,
}

fn controllable_path(game: &Game, path: &Path) -> bool {
    let Ok(client) = executable(&game.file) else {
        return false;
    };
    let client = PathBuf::from(normal_path(&client));
    let watch = PathBuf::from(normal_path(path));
    if watch == client {
        return true;
    }
    if let Some((publisher, root)) = game.publisher_game() {
        return normal_path(&root.join(publisher.shipping())) == watch.to_string_lossy();
    }
    client
        .parent()
        .is_some_and(|root| root.parent().is_some() && watch.starts_with(root))
}

impl Session {
    pub fn stop_state(&self) -> StopState {
        if self.stopped.is_some() {
            return StopState::Unavailable;
        }
        self.control
            .as_ref()
            .map_or(StopState::Unavailable, |c| c.state(Instant::now()))
    }
    fn verified(&self) -> Result<&Control> {
        let invalid = "Could not verify this game instance. Exit from the game.";
        let control = self.control.as_ref().ok_or(invalid)?;
        let Tracking::File(path, Some(original)) = &self.tracking else {
            return Err(invalid.into());
        };
        if self.stopped.is_some()
            || Identity::read(original) != Some(control.identity)
            || luma_native::files::existing_id(path) != Some(control.file)
            || matching_process(path, true)?
                .as_ref()
                .and_then(Identity::read)
                != Some(control.identity)
        {
            return Err(invalid.into());
        }
        Ok(control)
    }
    pub fn request_stop(&mut self) -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::*;
        if self.stop_state() != StopState::Ready {
            return Err("Stop unavailable.".into());
        }
        let c = self.verified()?;
        let hwnd = HWND(c.window as *mut _);
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != c.identity.pid
                || !IsWindowVisible(hwnd).as_bool()
                || GetLastActivePopup(hwnd) != hwnd
            {
                return Err("Check the game window for a dialog, then try again.".into());
            }
            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
        }
        if let Some(c) = self.control.as_mut() {
            c.requested = Some(Instant::now());
        }
        Ok(())
    }
    pub fn force_candidate(&self) -> Result<Identity> {
        if self.stop_state() != StopState::CanForce {
            return Err("Wait for the game to close.".into());
        }
        Ok(self.verified()?.identity)
    }
    pub fn force_quit(&mut self, confirmed: Identity) -> Result<()> {
        if self.force_candidate()? != confirmed {
            return Err("The game instance changed.".into());
        }
        unsafe {
            let handle = Process(OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                confirmed.pid,
            )?);
            if Identity::read(&handle) != Some(confirmed) {
                return Err("The game instance changed.".into());
            }
            TerminateProcess(handle.0, 1)?;
        }
        if let Some(c) = self.control.as_mut() {
            c.quitting = true;
        }
        Ok(())
    }
    pub fn start(id: usize, game: &Game) -> Result<Self> {
        let mut attempt = game.clone();
        if let Some(choice) = &game.trial {
            attempt.direct = matches!(choice, Trial::Direct);
            attempt.launcher = match choice {
                Trial::Direct => None,
                Trial::Launcher(path) => Some(path.clone()),
            };
        }
        let game = &attempt;
        Launcher::cancel_pending();
        let mut close = None;
        let launched_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos() as u64
            / 100
            + 116444736000000000;
        let tracking = launch(game, &mut close)?;
        // A previously running game can be timed but is never a stop target.
        // Keep arbitrary custom watch paths outside this installation read-only.
        let expected_file = match &tracking {
            Tracking::File(path, None) if controllable_path(game, path) => {
                luma_native::files::existing_id(path)
            }
            _ => None,
        };
        let local = matches!(
            game.launch_route(),
            LaunchRoute::Direct | LaunchRoute::Custom
        ) && matches!(tracking, Tracking::File(_, None))
            && game
                .file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        let auto = (|| {
            if !game.auto_start {
                return None;
            }
            let (publisher, root) = game.publisher_game()?;
            let plan = publisher_plan(game)?;
            let launcher = publisher.launcher(root)?;
            if plan.target != launcher
                || !plan.watch.is_file()
                || !matches!(tracking, Tracking::File(_, None))
            {
                return None;
            }
            Some(crate::autostart::Attempt::start(
                publisher, launcher, plan.watch,
            ))
        })();
        Ok(Self {
            expected_file,
            launched_at,
            control: None,
            trial: game.trial.clone().filter(|_| local),
            evidence: Evidence::default(),
            local,
            direct_watch: game.launch_route() == LaunchRoute::Direct
                && game.watch.as_ref().is_none_or(|p| p == &game.file),
            id,
            tracking,
            auto,
            close,
            requested: Instant::now(),
            started: None,
            exit_at: None,
            saved: 0,
            stopped: None,
            pending: None,
        })
    }

    pub fn launch_hint(&self) -> Option<&'static str> {
        if self.evidence.pid != 0 && !self.playing() {
            return Some("Waiting for game confirmation…");
        }
        self.auto.as_ref().map(|a| a.status())
    }

    pub fn confirmed_choice(&mut self) -> Option<Change> {
        if !self.evidence.confirmed {
            return None;
        }
        Some(Change::Manage(match self.trial.take()? {
            Trial::Direct => profile::Management::Direct(true),
            Trial::Launcher(path) => profile::Management::Launcher(path),
        }))
    }
    pub fn offer_retry(&self) -> bool {
        self.local && !self.playing() && self.stopped.is_some()
    }

    pub fn playing(&self) -> bool {
        self.started.is_some()
    }

    pub fn elapsed(&self) -> u64 {
        self.stopped.unwrap_or_else(|| {
            self.started.map_or(0, |(_, t)| {
                self.exit_at
                    .as_ref()
                    .and_then(|end| end.get())
                    .copied()
                    .unwrap_or_else(Instant::now)
                    .saturating_duration_since(t)
                    .as_millis() as u64
            })
        })
    }

    pub fn unsaved(&self) -> u64 {
        self.elapsed().saturating_sub(self.saved)
    }

    pub fn confirming_window(&self) -> bool {
        self.stopped.is_none()
            && !self.playing()
            && matches!(self.tracking, Tracking::File(_, Some(_)))
    }
    pub fn tick(&mut self) -> Result<()> {
        if self.stopped.is_some() {
            return Ok(());
        }
        // Once confirmed, never attach to a different process on PID/EXE reuse.
        let running = match &self.tracking {
            Tracking::File(_, Some(process)) if self.playing() => {
                match unsafe { WaitForSingleObject(process.0, 0) } {
                    WAIT_TIMEOUT => true,
                    WAIT_OBJECT_0 => false,
                    _ => return Err("Cannot verify the running game.".into()),
                }
            }
            _ => self.tracking.running()?,
        };
        if running {
            self.auto = None;
            if !self.playing() {
                let now = Instant::now();
                match &self.tracking {
                    Tracking::File(_, Some(process)) => {
                        let pid = unsafe { GetProcessId(process.0) };
                        self.evidence.observe(pid, game_window(pid), now);
                    }
                    // Steam provides an app-specific Running flag rather than a window PID.
                    Tracking::Steam(_) => self.evidence.observe(1, Some(0), now),
                    Tracking::File(_, None) => return Err("Game process unavailable.".into()),
                }
                self.confirm_start(now);
            }
        } else if self.playing() {
            self.stop();
            if let (Some(launcher), Tracking::File(watch, _)) = (self.close.take(), &self.tracking)
            {
                launcher.after_exit(watch.clone());
            }
        } else if self.evidence.pid != 0 {
            if self.evidence.disappeared(Instant::now()) {
                self.stop();
            }
        } else if self.local
            && self.direct_watch
            && self.requested.elapsed() > Duration::from_secs(45)
        {
            self.stop();
        } else if self.requested.elapsed() > Duration::from_secs(900) {
            return Err("The game process was not detected.".into());
        }
        Ok(())
    }

    fn confirm_start(&mut self, now: Instant) {
        if self.evidence.confirmed && self.started.is_none() {
            if let Some(start) = self.evidence.visible_since {
                let verified_ms = now.duration_since(start).as_millis() as u64;
                self.started = Some((profile::now().saturating_sub(verified_ms), start));
                if let (Tracking::File(path, Some(process)), Some(window)) =
                    (&self.tracking, self.evidence.window)
                {
                    self.exit_at = process.watch_exit();
                    self.control = Control::capture(process, path, window, self.launched_at)
                        .filter(|c| {
                            Some(c.file) == self.expected_file
                                && c.identity.pid == self.evidence.pid
                        });
                }
            }
        }
    }

    pub fn stop(&mut self) {
        self.auto = None;
        self.stopped = Some(self.elapsed());
    }

    pub fn finished(&self) -> bool {
        self.stopped.is_some() && self.unsaved() == 0 && self.pending.is_none()
    }

    pub fn checkpoint(&mut self) -> Option<Change> {
        let (started, _) = self.started?;
        let elapsed = self.unsaved();
        if self.pending.is_some() || elapsed == 0 || (self.stopped.is_none() && elapsed < 60000) {
            return None;
        }
        self.pending = Some(elapsed);
        Some(Change::Playtime { started, elapsed })
    }

    pub fn acknowledge(&mut self, success: bool) {
        if let Some(elapsed) = self.pending.take() {
            if success {
                self.saved += elapsed;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_stable_game_window_confirms_a_trial() {
        let start = Instant::now();
        let mut e = Evidence::default();
        for (seconds, pid, visible) in [
            (0, 1, true),
            (14, 1, true),
            (15, 1, false),
            (30, 1, true),
            (44, 2, true),
            (58, 2, true),
        ] {
            e.observe(
                pid,
                visible.then_some(42),
                start + Duration::from_secs(seconds),
            );
            assert!(!e.confirmed);
        }
        e.observe(2, Some(42), start + Duration::from_secs(59));
        assert!(e.confirmed);
    }

    fn fixture(file: &str) -> Game {
        Game::from_record(&serde_json::json!({"id":"1","title":"Custom","file":file,"direct":true}))
            .unwrap()
    }
    #[test]
    fn auto_close_requires_official_launcher_and_shipping_tracker() {
        let mut g =
            fixture(r"D:\Games\SilverPalaceLauncherGlobal\Silver Palace\SilverPalaceClient.exe");
        let eligible = |g: &Game| close_candidate(g, &publisher_plan(g).unwrap()).is_some();
        g.auto_start = false;
        assert!(eligible(&g));
        g.auto_close = false;
        assert!(!eligible(&g));
        g.auto_close = true;
        g.watch = Some("other.exe".into());
        assert!(!eligible(&g));
        g.watch = None;
        g.launcher = Some("other.exe".into());
        assert!(!eligible(&g));
    }
    #[test]
    fn old_and_new_records_open_publishers_and_track_shipping_only() {
        for (root, exe, watch, launcher, args) in [
            (
                r"D:\Games\KuroGames Launcher\Wuthering Waves Game",
                "Wuthering Waves.exe",
                r"Client\Binaries\Win64\Client-Win64-Shipping.exe",
                r"D:\Games\KuroGames Launcher\launcher.exe",
                "--game Aki",
            ),
            (
                r"D:\Games\SilverPalaceLauncherGlobal\Silver Palace",
                "SilverPalaceClient.exe",
                r"SilverPalace\Binaries\Win64\SilverPalaceClient-Win64-Shipping.exe",
                r"D:\Games\SilverPalaceLauncherGlobal\Launcher.exe",
                "--from-shortcut",
            ),
        ] {
            for file in [exe, watch] {
                let g = fixture(Path::new(root).join(file).to_str().unwrap());
                let plan = publisher_plan(&g).unwrap();
                assert_eq!(plan.target, Path::new(launcher));
                assert_eq!(plan.args, Some(args));
                assert_eq!(plan.watch, Path::new(root).join(watch));
            }
        }
    }
    #[test]
    fn managed_launch_respects_custom_targets_and_excludes_store_games() {
        assert!(publisher_plan(&fixture(
            r"D:\Other\Client\Binaries\Win64\Client-Win64-Shipping.exe"
        ))
        .is_none());
        let mut g = fixture(r"D:\Elsewhere\Wuthering Waves.exe");
        assert!(publisher_plan(&g).unwrap().target.as_os_str().is_empty());
        g.launcher = Some(r"D:\Custom\MyShortcut.lnk".into());
        g.watch = Some(r"D:\Custom\Game.exe".into());
        let plan = publisher_plan(&g).unwrap();
        assert_eq!(plan.target, g.launcher.clone().unwrap());
        assert_eq!(plan.watch, g.watch.clone().unwrap());
        assert!(plan.args.is_none());
        g.epic = Some("demo".into());
        assert!(publisher_plan(&g).is_none());
    }
    #[test]
    fn unresolved_game_never_reaches_shell() {
        let mut game = fixture(r"D:\Unknown\Game.exe");
        game.direct = false;
        assert_eq!(
            launch(&game, &mut None).err().unwrap().to_string(),
            "Choose a launch method first."
        );
    }
    #[test]
    #[ignore = "read-only local library check"]
    fn verify_installed_launcher_routes_without_starting_games() {
        let library = PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("Luma/games.json");
        let mut count = 0;
        for g in crate::library::load(&library).unwrap() {
            println!("{} -> {:?}", g.title, g.launch_route());
            if let Some(plan) = publisher_plan(&g) {
                assert!(plan.target.is_file() && plan.watch.is_file());
                assert_ne!(plan.target, plan.watch);
                println!(
                    "{} {:?} -> {}",
                    plan.target.display(),
                    plan.args,
                    plan.watch.display()
                );
                count += 1;
            }
        }
        assert!(count >= 2);
    }
    #[test]
    fn process_exit_removes_delayed_tick_without_recounting_checkpoint() {
        let mut session = pending_session();
        let start = Instant::now() - Duration::from_secs(80);
        session.started = Some((100, start));
        session.saved = 60518;
        session.exit_at = Some(Arc::new(OnceLock::from(
            start + Duration::from_millis(73236),
        )));
        assert_eq!(session.elapsed(), 73236);
        session.stop();
        assert_eq!(session.unsaved(), 12718);
    }
    fn pending_session() -> Session {
        Session {
            expected_file: None,
            launched_at: 0,
            control: None,
            trial: None,
            evidence: Evidence::default(),
            local: false,
            direct_watch: false,
            id: 0,
            tracking: Tracking::Steam("0".into()),
            auto: None,
            close: None,
            requested: Instant::now(),
            started: None,
            exit_at: None,
            saved: 0,
            stopped: None,
            pending: None,
        }
    }

    #[test]
    fn unrelated_watch_and_preexisting_processes_cannot_be_stopped() {
        let game = fixture(r"D:\Games\Example\game.exe");
        assert!(!controllable_path(
            &game,
            Path::new(r"D:\Games\Other\game.exe")
        ));
        assert!(controllable_path(
            &game,
            Path::new(r"D:\Games\Example\Bin\client.exe")
        ));
        let mut s = pending_session();
        s.started = Some((1, Instant::now()));
        assert_eq!(s.stop_state(), StopState::Unavailable);
        assert!(s.request_stop().is_err());
        assert!(s.force_candidate().is_err());
    }
    #[test]
    fn force_is_locked_until_grace_expires_and_is_bound_to_process_birth() {
        let now = Instant::now();
        let id = Identity { pid: 10, born: 15 };
        assert_ne!(id, Identity { pid: 10, born: 16 });
        let mut control = Control {
            identity: id,
            window: 1,
            file: luma_native::files::existing_id(&std::env::current_exe().unwrap()).unwrap(),
            requested: None,
            quitting: false,
        };
        assert_eq!(control.state(now), StopState::Ready);
        control.requested = Some(now);
        assert_eq!(
            control.state(now + Duration::from_secs(5)),
            StopState::Closing
        );
        assert_eq!(
            control.state(now + Duration::from_secs(6)),
            StopState::CanForce
        );
        control.quitting = true;
        assert_eq!(
            control.state(now + Duration::from_secs(10)),
            StopState::Quitting
        );
    }
    #[test]
    fn failed_trial_and_dialog_never_commit_playtime_or_choice() {
        let mut s = pending_session();
        s.local = true;
        s.trial = Some(Trial::Direct);
        let now = Instant::now();
        for (secs, window) in [(0, Some(5)), (14, None), (75, None)] {
            let t = now + Duration::from_secs(secs);
            s.evidence.observe(9, window, t);
            s.confirm_start(t);
            assert!(!s.playing());
            assert!(s.checkpoint().is_none());
        }
        s.stop();
        assert!(s.offer_retry() && s.finished());
        assert!(s.confirmed_choice().is_none() && s.checkpoint().is_none());
        assert_eq!(s.unsaved(), 0);
    }

    #[test]
    fn handoff_discards_splash_and_credits_only_the_final_window() {
        let mut s = pending_session();
        let start = Instant::now() - Duration::from_secs(50);
        s.evidence.observe(10, Some(5), start);
        assert!(!s.evidence.disappeared(start + Duration::from_secs(10)));
        s.evidence
            .observe(11, Some(6), start + Duration::from_secs(12));
        let game = start + Duration::from_secs(25);
        s.evidence.observe(11, Some(7), game);
        s.evidence
            .observe(11, Some(7), game + Duration::from_secs(14));
        assert!(!s.evidence.confirmed);
        s.evidence
            .observe(11, Some(7), game + Duration::from_secs(15));
        s.confirm_start(game + Duration::from_secs(15));
        assert_eq!(s.started.unwrap().1, game);
        s.stop();
        assert!(matches!(
            s.checkpoint(),
            Some(Change::Playtime {
                elapsed: 25000..=29999,
                ..
            })
        ));
    }

    #[test]
    fn launcher_cannot_track_itself_even_via_alias_or_shortcut() {
        let root = std::env::temp_dir().join(format!("luma-check-{}", profile::new_id().unwrap()));
        fs::create_dir(&root).unwrap();
        let game = root.join("Game.exe");
        let alias = root.join("Alias.exe");
        let launcher = root.join("Launcher.exe");
        let shortcut = root.join("Shortcut.lnk");
        fs::write(&game, []).unwrap();
        fs::write(&launcher, []).unwrap();
        fs::hard_link(&game, &alias).unwrap();
        assert!(check_tracking(&game, Some(&launcher)).is_ok());
        assert!(check_tracking(&launcher, None).is_err());
        assert!(check_tracking(&game, Some(&game)).is_err());
        assert!(check_tracking(&game, Some(&alias)).is_err());
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
                link.SetPath(&HSTRING::from(game.as_os_str())).unwrap();
                link.cast::<IPersistFile>()
                    .unwrap()
                    .Save(&HSTRING::from(shortcut.as_os_str()), true)
                    .unwrap();
                assert_eq!(
                    normal_path(&executable(&shortcut).unwrap()),
                    normal_path(&game)
                );
                assert!(check_tracking(&game, Some(&shortcut)).is_err());
            }
            CoUninitialize();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_final_write_retries_only_the_frozen_interval() {
        let mut session = pending_session();
        session.started = Some((100, Instant::now() - Duration::from_secs(61)));
        let Some(Change::Playtime { elapsed: first, .. }) = session.checkpoint() else {
            panic!()
        };
        session.started = Some((100, Instant::now() - Duration::from_millis(first + 1000)));
        session.stop();
        assert!(session.checkpoint().is_none());
        session.acknowledge(true);
        let remaining = session.unsaved();
        assert_eq!(session.elapsed(), first + remaining);
        assert!(session.checkpoint().is_some());
        session.acknowledge(false);
        std::thread::sleep(Duration::from_millis(10));
        session.tick().unwrap();
        let Some(Change::Playtime { elapsed, .. }) = session.checkpoint() else {
            panic!()
        };
        assert_eq!(elapsed, remaining);
        session.acknowledge(true);
        assert!(session.finished());
    }
}
