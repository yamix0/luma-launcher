use std::path::Path;
use windows::{core::BOOL, Win32::UI::WindowsAndMessaging::*};

pub struct Effects {
    pub island: bool,
    pub press: bool,
    pub flight: bool,
    pub scroll: bool,
}

impl Effects {
    pub fn new(enabled: bool, benchmark: Option<&Path>) -> Self {
        let mut animations = BOOL(1);
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&mut animations as *mut BOOL).cast()),
                Default::default(),
            );
        }
        let mode = benchmark.and_then(|dir| std::fs::read_to_string(dir.join("effects.txt")).ok());
        let mode = mode.as_deref().map(str::trim);
        let reduced = !enabled || !animations.as_bool();
        let selected =
            |name| !reduced && (matches!(mode, None | Some("all")) || mode == Some(name));
        Self {
            island: selected("island"),
            press: selected("press"),
            flight: selected("flight"),
            scroll: selected("scroll"),
        }
    }
}
