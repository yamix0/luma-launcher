# Repository Guidelines

## Layout

Luma is a Rust launcher for Windows x64. The Cargo workspace lives in `native/`. The entry point is `native/src/main.rs`. Use `window.rs` for Win32 events, `view.rs` for layout and `artwork.rs` for image loading. Discovery, downloads, playback, profile storage and updates each have dedicated modules.

Use `native/src/render.rs` for Direct2D drawing and DirectWrite text. Branding lives in `assets/branding/` and screenshots in `docs/screenshots/`. The NSIS script is `native/installer.nsi`.

## Build and test

Use Rust 1.90 or later with MSVC, the Windows SDK and NSIS 3. Run these commands from the repository root.

- `cargo run --release --locked -p luma-native --manifest-path native/Cargo.toml` launches Luma.
- `cargo test --release --locked -p luma-native --manifest-path native/Cargo.toml` runs the Rust tests.
- `cargo fmt -p luma-native --manifest-path native/Cargo.toml --check` checks formatting.
- `.\native\build.ps1` builds the installer and SHA-256 file in `dist/`.

## Coding and verification

Use rustfmt, four-space indentation, snake_case for functions and modules, and UpperCamelCase for types. Keep network and disk work off the UI thread. Preserve hidden games, unknown JSON fields, settings, artwork and playtime when modifying profiles.

Use descriptive Rust test names alongside the affected module. Run the installer checks in a clean Windows account using `native/tests/upgrade.ps1`. CI uses a simulated 0.1.6 installation. Pass `-Electron` with an external 0.1.6 setup for a real migration. See `native/README.md` for commands.

## Commits and pull requests

Use short imperative subjects such as “Preserve artwork during upgrades”. Explain the user-visible change, link related issues and report test results. Include screenshots for UI changes. Match release tags to the Cargo version and verify the Windows workflow.
