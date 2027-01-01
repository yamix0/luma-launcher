# Luma Launcher

Luma is a Rust game library for Windows x64. It scans Steam and Epic Games installations, loads artwork as you scroll and tracks playtime. The interface is in English.

[Download the latest release](https://github.com/yamix0/luma-launcher/releases/latest) · [Tiếng Việt](#tiếng-việt) · [Developer guide](native/README.md)

![Luma library grid](docs/screenshots/grid.png)

[View game details](docs/screenshots/detail.png)

## Install and upgrade

Download `Luma-Setup-<version>-x64.exe` and run it as your regular Windows user. To upgrade from Electron 0.1.6, close Luma and run the Rust installer directly. Setup uses the existing installation directory and keeps the profile in `%APPDATA%\Luma`.

Uninstall keeps your data by default. To remove the library, playtime, settings, backups, saved artwork, cache and saved SteamGridDB key, select **Also delete my Luma data** and confirm. Games and original images outside the profile stay on disk.

Installed copies check for stable releases at startup and every six hours. Press F6 in the library to check manually. Luma verifies the download size and SHA-256 before installing. Finish active games and scans before restarting.

## Library controls

- Use **Add game → Deep scan…** to search a drive or folder once. Cancel with Esc or review the results and click **Add selected**. The location is never added to background monitoring.
- Luma detects new installations in the background and caches scan results in SQLite. Press F5 to review games from Steam, Epic, local folders, Registry and Windows shortcuts. Use **Choose EXE** to switch a proposed game to direct launch. Only **Add selected** imports the checked games.
- Search by title or initials. Use Ctrl+F to focus search and Esc to clear it.
- Select a game from the carousel. Use **View all** to browse the grid and open game details. Press Enter or Space to play from the home screen.
- Use the **…** menu to choose a cover or background from your PC.
- Luma keeps linked images first, then checks free sources before using optional SteamGridDB artwork. Set your key in **Settings → SteamGridDB API key**. Use **… → Artwork → Browse SteamGridDB** to preview and apply a cover, background, logo or fallback icon.

## Tiếng Việt

Tải bộ cài Windows x64 từ [GitHub Releases](https://github.com/yamix0/luma-launcher/releases/latest). Để nâng cấp từ Electron 0.1.6, hãy đóng Luma rồi chạy bộ cài Rust. Bộ cài dùng lại thư mục cài đặt cũ và giữ nguyên thư viện, cài đặt, ảnh và thời gian chơi trong `%APPDATA%\Luma`.

Khi gỡ ứng dụng, Luma mặc định giữ dữ liệu. Để xóa thư viện, thời gian chơi, cài đặt, bản sao lưu, ảnh đã lưu, bộ nhớ đệm và khóa SteamGridDB, chọn **Also delete my Luma data** rồi xác nhận. Game và ảnh gốc bên ngoài thư mục hồ sơ vẫn được giữ nguyên.

Giao diện dùng tiếng Anh. Nhấn F5 để duyệt game từ Steam, Epic Games, thư mục cục bộ, Registry và shortcut Windows. Dùng **Choose EXE** để chuyển sang mở trực tiếp và **Add selected** để xác nhận nhập các game đã chọn. Nhấn **+** để thêm game, Ctrl+F để tìm kiếm và F6 để kiểm tra bản cập nhật. Chọn game trên dải thẻ rồi nhấn Enter hoặc Space để chơi. Chọn **View all** để mở lưới, hoặc **…** để chọn ảnh bìa và ảnh nền.

## Development

Use Windows x64, Rust 1.90 or later with the MSVC toolchain, the Windows SDK and NSIS 3. Run these commands from the repository root.

```powershell
cargo test --release --locked -p luma-native --manifest-path native/Cargo.toml
cargo run --release --locked -p luma-native --manifest-path native/Cargo.toml
.\native\build.ps1
```

The build writes the NSIS installer and SHA-256 file to `dist/`. See the [developer guide](native/README.md) for migration tests and rendering details.
