use crate::{
    autostart::close::Launcher,
    library::{Game, LaunchRoute, Trial},
    profile::{self, Change},
};
use std::{
    fs,
    path::{Path, PathBuf},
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
                    if QueryFullProcessImageNameW(
                        handle,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut n,
                    )
                    .is_ok()
                        && normal_path(Path::new(&String::from_utf16_lossy(&buf[..n as usize])))
                            == path
                    {
                        return Ok(Some(process));
                    }
                }
            }
            if Process32NextW(snapshot.0, &mut entry).is_err() {
                return Ok(None);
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
    if !watched.is_absolute()
        || !watched
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("Choose a valid game executable.".into());
    }
    let mut tracking = Tracking::File(watched, None);
    if tracking.running()? {
        return Ok(tracking);
    }
    if publisher.is_some() && (!target.is_absolute() || !target.is_file()) {
        return Err("Launcher not found. Use More > Launch settings > Choose launcher.".into());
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
    visible_since: Option<Instant>,
    confirmed: bool,
}
impl Evidence {
    fn observe(&mut self, pid: u32, visible: bool, now: Instant) {
        if self.pid != pid || !visible {
            self.visible_since = None;
            self.pid = pid;
        }
        if visible
            && pid != 0
            && now.duration_since(*self.visible_since.get_or_insert(now)) >= Duration::from_secs(15)
        {
            self.confirmed = true;
        }
    }
}

fn game_window(pid: u32) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::*;
    struct Check {
        pid: u32,
        visible: bool,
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
                if String::from_utf16_lossy(&class[..len]) == "#32770" {
                    check.dialog = true;
                } else if len > 0
                    && IsWindowEnabled(hwnd).as_bool()
                    && GetLastActivePopup(hwnd) == hwnd
                {
                    let mut r = RECT::default();
                    check.visible |=
                        GetClientRect(hwnd, &mut r).is_ok() && r.right >= 320 && r.bottom >= 180;
                }
            }
            true.into()
        }
    }
    let mut check = Check {
        pid,
        visible: false,
        dialog: false,
    };
    unsafe {
        EnumWindows(Some(visit), LPARAM(&mut check as *mut Check as isize)).is_ok()
            && check.visible
            && !check.dialog
    }
}

pub struct Session {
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
    saved: u64,
    stopped: Option<u64>,
    pending: Option<u64>,
}

impl Session {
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
        let tracking = launch(game, &mut close)?;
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
            saved: 0,
            stopped: None,
            pending: None,
        })
    }

    pub fn launch_hint(&self) -> Option<&'static str> {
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
        self.local
            && !self.evidence.confirmed
            && self
                .stopped
                .is_some_and(|ms| ms < 30000 || self.trial.is_some())
    }

    pub fn playing(&self) -> bool {
        self.started.is_some()
    }

    fn elapsed(&self) -> u64 {
        self.stopped.unwrap_or_else(|| {
            self.started
                .map_or(0, |(_, t)| t.elapsed().as_millis() as u64)
        })
    }

    pub fn unsaved(&self) -> u64 {
        self.elapsed().saturating_sub(self.saved)
    }

    pub fn tick(&mut self) -> Result<()> {
        if self.stopped.is_some() {
            return Ok(());
        }
        if self.tracking.running()? {
            if self.local && !self.evidence.confirmed {
                if let Tracking::File(_, Some(process)) = &self.tracking {
                    let pid = unsafe { GetProcessId(process.0) };
                    self.evidence.observe(pid, game_window(pid), Instant::now());
                }
            }
            self.auto = None;
            self.started
                .get_or_insert_with(|| (profile::now(), Instant::now()));
        } else if self.playing() {
            if let (Some(launcher), Tracking::File(watch, _)) = (self.close.take(), &self.tracking)
            {
                launcher.after_exit(watch.clone());
            }
            self.stop();
        } else if self.local
            && self.direct_watch
            && self.requested.elapsed() > Duration::from_secs(15)
        {
            self.stop();
        } else if self.requested.elapsed() > Duration::from_secs(900) {
            return Err("The game process was not detected.".into());
        }
        Ok(())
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
            e.observe(pid, visible, start + Duration::from_secs(seconds));
            assert!(!e.confirmed);
        }
        e.observe(2, true, start + Duration::from_secs(59));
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
    fn failed_final_write_retries_only_the_frozen_interval() {
        let mut session = Session {
            trial: None,
            evidence: Evidence::default(),
            local: false,
            direct_watch: false,
            id: 0,
            tracking: Tracking::Steam("0".into()),
            auto: None,
            close: None,
            requested: Instant::now(),
            started: Some((100, Instant::now() - Duration::from_secs(61))),
            saved: 0,
            stopped: None,
            pending: None,
        };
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
