use crate::window::App;
use std::{fs, path::PathBuf, time::Instant};
use windows::Win32::{Foundation::HWND, Graphics::Dwm::DwmFlush, UI::WindowsAndMessaging::*};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub struct Benchmark {
    dir: PathBuf,
    start: Instant,
    hwnd: HWND,
    initial: bool,
    step: usize,
    search: Vec<f64>,
    scroll: Vec<f64>,
    press: Vec<f64>,
    detail: Vec<f64>,
}

fn elapsed(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}

impl Benchmark {
    pub fn new(dir: PathBuf, start: Instant, hwnd: HWND) -> Self {
        Self {
            dir,
            start,
            hwnd,
            initial: true,
            step: 0,
            search: vec![],
            scroll: vec![],
            press: vec![],
            detail: vec![],
        }
    }
    pub fn first(&self) -> Result<()> {
        unsafe { DwmFlush()? };
        fs::write(self.dir.join("first"), elapsed(self.start).to_string())?;
        Ok(())
    }
    pub fn ready(&mut self, app: &App) -> Result<()> {
        if !self.initial {
            return Ok(());
        }
        self.initial = false;
        unsafe { DwmFlush()? };
        let v = &app.view;
        fs::write(
            self.dir.join("ready"),
            serde_json::json!({
                "ms":elapsed(self.start),"visible":v.range().len(),"count":v.shown.len(),
                "press":app.effects.press,"flight":app.effects.flight,"scroll":app.effects.scroll,
                "width":v.width,"height":v.height,"requests":app.art.requests
            })
            .to_string(),
        )?;
        Ok(())
    }
    pub fn step(&mut self, app: &mut App) -> Result<()> {
        if self.initial {
            return Ok(());
        }
        let start = Instant::now();
        match self.step {
            0..=3 => {
                app.view.query = ["s", "st", "star", ""][self.step].into();
                app.view.filter();
            }
            4..=19 => app.scroll(132.)?,
            20..=23 => app.press(app.view.favorite)?,
            24..=31 => {
                if self.step.is_multiple_of(2) {
                    let index = app.view.range().start + app.view.columns;
                    let id = *app
                        .view
                        .shown
                        .get(index)
                        .ok_or("Benchmark requires a full second row")?;
                    if app.art.get(id).is_none() {
                        return Err("Cover not ready for detail benchmark".into());
                    }
                    app.view.open_detail(index);
                } else {
                    app.view.back();
                }
            }
            _ => {
                fs::write(
                    self.dir.join("result.json"),
                    serde_json::json!({
                        "search":self.search,"scroll":self.scroll,"press":self.press,
                        "detail":self.detail,"requests":app.art.requests
                    })
                    .to_string(),
                )?;
                unsafe {
                    DestroyWindow(self.hwnd)?;
                }
                return Ok(());
            }
        }
        app.paint(self.step >= 24)?;
        unsafe { DwmFlush()? };
        match self.step {
            0..=3 => self.search.push(elapsed(start)),
            4..=19 => self.scroll.push(elapsed(start)),
            20..=23 => self.press.push(elapsed(start)),
            24..=31 if self.step.is_multiple_of(2) => self.detail.push(elapsed(start)),
            _ => {}
        }
        fs::write(
            self.dir.join(format!("done{}", self.step)),
            elapsed(start).to_string(),
        )?;
        self.step += 1;
        Ok(())
    }
}
