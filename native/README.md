# Luma Native

A standalone Windows x64 launcher written in Rust. It uses the existing Luma library and settings in `%APPDATA%\Luma`. Close the Electron version before using the same profile. Library edits, discoveries and playtime are saved in the background.

Before the first change in each run, Luma saves the original library as `games.json.before-native-<timestamp>-<pid>.bak`. It updates the latest JSON by game ID, preserving hidden entries and extra fields. The native build reads preferences without rewriting `settings.json`.

## Run

From the repository root, use the Rust MSVC toolchain (1.90 or later) and Windows SDK.

```powershell
cargo build --release --locked --manifest-path native/Cargo.toml
cargo test --release --locked --manifest-path native/Cargo.toml -p luma-native
.\native\tests\management.ps1
.\native\tests\management.ps1 -Scan
.\native\target\release\luma-native.exe
.\native\target\release\luma-native.exe --library "D:\Library\games.json" --snapshot "D:\Library\home.png"
```

Type to search by title, words or initials. Ctrl+F focuses the search field, Esc clears it, and Tab switches between search and the grid. Use the mouse wheel, arrows, Page Up, Page Down, Home or End to navigate. Click Favorites to toggle the filter. Use + to add an executable or shortcut.

Select a card or use the left and right arrows to switch games. Choose View all or press Down to open the grid. Select a grid item for details. Press Esc to return and Enter or Space to play the selected game on the home screen. Add `--grid` or `--more` to a snapshot command to capture the grid or expanded game menu. The management smoke test launches a separate temporary library and checks edits and recovery through Win32 messages.

## Managing games

- Open **More** to rename a game, edit its collection or open its folder. Enter saves and Esc cancels. Clear the collection name to remove the assignment.
- **Artwork** can refresh automatically sourced images or choose a cover, background or logo. New selections are copied into `art/custom` beside the library. Existing external links are preserved. Keep the original files for old links or reselect them to create managed copies.
- For local games, **Launch settings** supports automatic launch, direct launch, a custom launcher and a separate executable to track. Reset tracking restores automatic process detection.
- Local Wuthering Waves and Silver Palace clients require their publisher launcher. **Play** opens KURO GAMES or Silver Palace using the publisher's shortcut options. If Auto Start cannot confirm readiness, click Start in that launcher. Luma waits up to 15 minutes for the game process before timing out. Time spent in the launcher does not count as playtime. Existing client records work without reimporting, including older direct-launch entries. If the launcher is installed elsewhere, use **More → Launch settings → Choose launcher** to select its official EXE or shortcut.
- Filter by **Recent**, **Collections**, **Hidden** or **Removed**. Removing a game retains a hidden record with its playtime and artwork. Restore it from **Removed → More → Restore to library**. Game files stay in place.
- **Add game → Review skipped games** shows previously ignored paths. Select the games to stage under Removed, then click **Save to Removed**. Restore individual games from that filter. This leaves legacy settings unchanged.

### Choosing how to launch

Steam and Epic entries use their stores. Local Silver Palace and Wuthering Waves clients use their official launcher, even for older records with a direct flag. Luma recognizes direct launch for known HoYoPlay clients and Bayonetta by executable and installation folder. Renaming a game does not affect detection. These rules do not test whether a new publisher build still supports direct launch.

For an unrecognized local EXE, **Play** looks for `Launcher.exe` beside the game, in its `Launcher` subfolder and at the game root for `Binaries\Win64` layouts. It never searches an entire drive. Newly imported Deep Scan portable games and games without a candidate try direct launch first. For other unknown games with a candidate, press **D** for direct launch or **L** to use the detected launcher. You can browse for a different EXE or shortcut. Esc cancels.

If the game exits early, Luma offers another method. Use **More → Launch settings → Find Launcher.exe** to switch manually. Direct and custom launcher trials for local EXEs only replace the saved preference after the tracked game process shows a non-dialog window for 15 seconds. This is a heuristic. A long splash screen may qualify and a game without a visible window may never qualify. The original EXE remains the playtime target unless you set **Track executable**. **Auto · Detect** clears a saved override. Store entries, publisher-managed games and added shortcuts retain their existing behavior.

Run `./native/tests/management.ps1 -LaunchChoice` after building release to test an early exit, launcher recovery, delayed save, repeat launch and playtime using temporary Windows executables.

### Auto Close

Use **More → Launch settings → Auto Close** for each local Silver Palace or Wuthering Waves installation. It defaults to on independently of Auto Start. The official launcher and default game tracking path are required.

After a tracked game exits, Luma waits up to ten seconds for the publisher window to return. It checks that the window belongs to a process started by this launch and that the same idle Start control appears twice. Existing launchers, detected updates, dialogs and uncertain states are left alone. Cancelling launch or closing Luma does not trigger Auto Close. Luma requests a normal window close once. The publisher may minimize to the tray or ask for confirmation.

### Experimental Auto Start

For local Wuthering Waves and Silver Palace installations, **More → Launch settings → Auto Start** toggles the feature per game. It defaults to on for the recognized official launcher paths. Custom launchers, Steam and Epic keep their usual behavior.

After you press **Play**, keep the publisher window in front. If it is already open behind Luma, Luma can bring it forward while Luma still has focus. For up to 18 seconds, Luma looks for the English Start action using Windows UI Automation. It requires two stable reads and sends at most one start action. KURO GAMES uses UI Automation Invoke. For Silver Palace, Luma sends a press and release directly to the launcher at the current center of the Start Game label. Keep the button uncovered. The system pointer stays in place. An update, download, repair, dialog or unrecognized action leaves control with you. No automatic retry follows an update. If the game does not start, press Start yourself. Cancel waiting in Luma to stop detection.

The launcher tracks a single game per session and saves elapsed time every minute and on exit. It moves to the system tray while a game runs and restores the window on completion. Click the tray icon to reopen Luma.

Local JPG, PNG, WebP, GIF, ICO and BMP files are supported. Animated images show a still frame. Missing or unsupported files show initials. Two workers decode only the visible rows, with a maximum thumbnail edge of 512 pixels. Luma caches the visible bitmaps and releases offscreen images.

## Updates and Windows installer

The installed app checks GitHub Releases at startup and every six hours. F6 and **Check for updates** only check availability. Use the action under the search field to download, cancel or install. Installation requires confirmation. Luma accepts newer stable x64 releases and verifies the installer size and SHA-256 digest before caching it and again before launch. Finish any active game or scan before installing. Portable builds and custom library sessions skip update checks.

Run `./native/build.ps1` from the repository root with NSIS 3 on PATH, or pass `-MakeNsis` with the full path to `makensis.exe`. The script builds the x64 MSVC binary and writes the versioned installer and SHA-256 file to `dist/`. Use the version in `native/Cargo.toml` for release tags.

Setup uses the Electron per-user registration and existing install directory. Close Luma before running Setup manually. The updater passes `/S --updated --force-run` to replace the installed app and restart it. Uninstall leaves the entire profile in `%APPDATA%\Luma`.

Run the migration test in a clean Windows account. The default fixture recreates the 0.1.6 registry entries and file layout. Pass `-Electron` with an external 0.1.6 installer to test the original release. Both paths compare every profile file by hash, check a locked executable and test removal and reinstallation. Add `-CheckRestart` on an interactive desktop to test automatic restart and cached installer cleanup.

```powershell
.\native\tests\upgrade.ps1 -Native .\dist\Luma-Setup-0.1.7-x64.exe `
  -Binary .\native\target\x86_64-pc-windows-msvc\release\luma-native.exe
cargo test --release --locked --manifest-path native/Cargo.toml -p luma-native github_release_lookup -- --ignored
```

## Read-only local scan preview

The standalone `luma-scan` executable and launcher share a scanner. The CLI prints JSON and never launches games, downloads artwork, imports records or updates the library. Add `--system` to include Steam, Epic, Registry hints, local game locations and Windows shortcuts. The CLI only writes a cache when given `--cache-dir`.

```powershell
cargo build --locked --release --manifest-path native/Cargo.toml --bin luma-scan
.\native\target\release\luma-scan.exe --system
.\native\target\release\luma-scan.exe --system --cache-dir "$env:TEMP\LumaScanCache"
.\native\target\release\luma-scan.exe "D:\Games" "E:\Local Games"
.\native\target\release\luma-scan.exe --no-library "D:\Games"
.\native\target\release\luma-scan.exe --library "D:\Test\games.json" "D:\Games"
```

By default, the scanner compares candidates with `%APPDATA%\Luma\games.json`, including hidden and removed records. Supply installation folders or their parents. It skips child junctions, symbolic links and common support directories. Check `truncated` (50,000-directory limit) and `unreadable` before relying on the result.

The local scanner recognizes Unity layouts, Unreal Win64 shipping builds with packaged content, Silver Palace, Wuthering Waves and Bayonetta. It checks executable headers and ranks candidates within each installation. The proposed `launch` and `watch` paths are independent. Scores below 80, close alternatives, shared binaries or conflicting records trigger `review`. Inspect `reviewReasons`, `alternatives` and `existing` before choosing an executable. Even high-scoring paths need runtime validation.

## Deep scan

Choose **Add game → Deep scan…** and select one drive or folder. Luma displays the current folder, folders checked, possible games and unreadable folders. **Cancel** or Esc discards the preview. Check the EXE for each game before clicking **Add selected**. The location is used once and is never registered for live discovery.

Deep scan searches local files within the selection. It also recognizes Godot sidecar packs, Ren'Py scripts and RPG Maker data. Use F5 for store manifests and system shortcuts.

For extracted games, select the game folder or its parent so that both binaries and assets are in scope. Deep scan combines evidence from common layouts such as `bin/x64`, `Data` and `Content/Paks` during one walk. It recognizes game libraries paired with assets, GameMaker data headers and media archive sets. It skips directories with more than 24 plausible executables.

The scanner favors EXE names matching the game folder, recognizes graphics and architecture suffixes and prefers x64 among equivalent variants. Close matches prompt you to check the path with **Choose EXE**. **Portable · Review** rows start unchecked. Select the row and click **Add selected** to import it. **In library** rows are locked to prevent duplicates. Detection does not verify the safety of a download.

One worker walks up to 250,000 folders, skipping child links, common system directories and caches. It reuses SQLite executable checks without storing a drive-wide directory index. If the limit is reached, scan smaller folders individually.

For a read-only JSON preview, run `./native/target/release/luma-scan.exe --deep "D:\Games"`. Progress goes to stderr. Only `--deep` accepts a drive root as a positional argument.

## Discovery and artwork

Press F5 or select Scan libraries in the top-right menu. Fresh profiles enable background discovery. Luma honors `auto` for startup, `liveDiscovery` for folder notifications, `roots` for additional folders and `ignored` for skipped paths. If `liveDiscovery` is absent, it follows `auto`. Pending legacy setup (`welcome: true`) suppresses both. The `--snapshot` and `--benchmark` modes disable automatic scans, SQLite caching and internet downloads.

Windows file notifications cover game folders and subfolders, store libraries, Start Menu shortcuts and Desktop links. Luma groups installation events until two seconds of quiet, with a 15-second limit per burst. While a game session or preview is active, the next background scan waits. A 30-minute idle reconciliation catches missed changes and refreshes watch locations. A background result appears as a count in the library. Press F5 to review it.

The scanner uses bundled SQLite in `cache/discovery.db` beside `games.json`. It checks creation time, modification time, size and attributes before reusing directory listings, EXE checks, shortcut targets and manifest data. It still checks folder metadata, installation paths and current library membership. Entries expire after 14 days. If the cache is locked or corrupt, scanning continues without it. Close Luma before removing a damaged cache. Luma rebuilds it on the next scan. The CLI reports cache hits and misses for individual inputs, not games.

**Review games** opens from the Add game button. Scroll or use the up and down keys to browse. Existing games are locked. New high-confidence games are preselected. Review candidates require a selection. **Choose EXE** switches the proposed entry to local direct launch, including for Steam and Epic. **Reset EXE** restores the original proposal. **Cancel** or Esc dismisses the preview without saving. Background discovery only reports results.

Only **Add selected** commits the selection. The worker checks that the files still exist, checks for duplicate paths and file identities, and rejects the entire batch if it would replace an existing game. It preserves hidden games, manual edits and playtime. To capture the preview without importing, run the launcher with `--scan-preview --snapshot preview.png`.

The scanner reads store manifests, Windows uninstall Registry entries and local EXE targets of Desktop and Start Menu shortcuts. It ignores shortcut arguments. Locations without enough game-specific evidence may be omitted. Registry and shortcut evidence can contribute to a single result. Store metadata takes priority over matching local detections.

Luma resolves covers and backgrounds independently. A readable linked file takes priority for its role. Luma checks named files in the game folder and its `artwork` subfolder, the Silver Palace launcher assets and the Steam library cache, including hashed asset directories. It looks up local and Epic titles on Steam using a unique exact normalized match. Wuthering Waves and Bayonetta also have known Steam IDs for artwork only.

For local Genshin Impact, Petit Planet, Honkai Star Rail, Zenless Zone Zero and Honkai Impact 3rd, Luma matches the EXE to the public HoYoPlay catalog. It downloads thumbnails for cards and backgrounds for the selected game. The Japanese Arknights client (`Arknights_JP/Arknights.exe`) uses the publisher's landscape image for both. These sources require no API key. Manually linked images take priority.

### SteamGridDB (optional)

Open **Settings → SteamGridDB API key**, paste a [personal API key](https://www.steamgriddb.com/profile/preferences/api) with Ctrl+V and select **Verify & save**. Luma checks the key before replacing the saved credential in Windows Credential Manager. **Remove** asks for confirmation. If no key is saved, Luma still honors the `STEAMGRIDDB_API_KEY` environment variable.

**More → Artwork → Find artwork** keeps linked files and tries local, cached, publisher and Steam sources before using SteamGridDB. Automatic matching uses store IDs or a unique normalized title. Requests may include the game title or store ID. Only the SteamGridDB API receives the key.

**More → Artwork → Browse SteamGridDB** opens the manual picker. Edit the search field and press Enter, or choose **All matches** to disambiguate a title. Switch between Cover, Background, Logo and Icon. Use the arrows or mouse wheel to browse six previews at a time. Click **All styles** or **All sizes** to cycle through the available filters. An icon is a fallback when cover and background images are unavailable.

Select a preview then click **Apply** or **Replace image** to save the original under `art/custom`. Only that role changes. Esc discards the selection. Luma caches automatic downloads in `art/native` and API responses for 24 hours in `art/native/steamgrid.db`. Linked images and cached files still work offline.

Run the large-library test and optional network check separately from the regular suite.

```powershell
cargo test --release --locked --manifest-path native/Cargo.toml -p luma-native large_library -- --ignored --nocapture
cargo test --release --locked --manifest-path native/Cargo.toml -p luma-native download_and_reuse_steam_cover -- --ignored
```

The scan test creates 2,500 Steam and 2,500 Epic records in a temporary directory. It measures an initial import and three repeat scans. Timings exclude fixture creation and artwork downloads.

## Grid benchmark

Build the release binary, then run `./native/bench/grid.ps1 -Runs 3` on an interactive Windows desktop with animations enabled. The script creates 1,000 games with synthetic JPEG covers and rotates five configurations between runs. Use `-Effects off,press,flight,scroll,all` to select configurations. The `off` mode keeps the existing selection and fade animations while disabling the three new effects. Pass `-Fixture` with a previous output directory to reuse its library and covers.

The script verifies active effects and records startup, artwork readiness, idle memory and CPU in `results.json`. Each run measures four search changes, sixteen scroll steps, four press responses and four detail openings. The `appTimings` values measure rendering through DwmFlush, excluding animation completion. The app honors the profile's `motion` setting and Windows client-area animation preference at startup.

## Rendering

Luma renders the window directly with Direct2D and uses DirectWrite for labels and icons. The same drawing code renders snapshots into a Windows Imaging Component bitmap. The Win32 message loop schedules animation frames only during transitions, scrolling and press feedback.
