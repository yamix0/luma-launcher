//! Identify launcher-managed installations by their client paths, never by display title.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublisherGame {
    Waves,
    Silver,
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
}

impl PublisherGame {
    pub fn identify(file: &Path) -> Option<(Self, &Path)> {
        let dir = file.parent()?;
        for game in [Self::Waves, Self::Silver] {
            if named(file, game.bootstrap()) {
                return Some((game, dir));
            }
            let mut part = file;
            let mut matched = true;
            for name in game.shipping().split('/').rev() {
                if !named(part, name) {
                    matched = false;
                    break;
                }
                part = part.parent()?;
            }
            if matched && (game == Self::Silver || named(part, "Wuthering Waves Game")) {
                return Some((game, part));
            }
        }
        None
    }
    pub fn bootstrap(self) -> &'static str {
        match self {
            Self::Waves => "Wuthering Waves.exe",
            Self::Silver => "SilverPalaceClient.exe",
        }
    }
    pub fn shipping(self) -> &'static str {
        match self {
            Self::Waves => "Client/Binaries/Win64/Client-Win64-Shipping.exe",
            Self::Silver => "SilverPalace/Binaries/Win64/SilverPalaceClient-Win64-Shipping.exe",
        }
    }
    pub fn launcher(self, root: &Path) -> Option<PathBuf> {
        let parent = root.parent()?;
        let (folder, exe) = match self {
            Self::Waves => ("KuroGames Launcher", "launcher.exe"),
            Self::Silver => ("SilverPalaceLauncherGlobal", "Launcher.exe"),
        };
        named(parent, folder).then(|| parent.join(exe))
    }
    // Fixed options from the publishers' Windows shortcuts. Never execute imported arguments.
    pub fn arguments(self) -> &'static str {
        match self {
            Self::Waves => "--game Aki",
            Self::Silver => "--from-shortcut",
        }
    }
}
