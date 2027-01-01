use crate::downloads::{Kind, Source};
use crate::library::Game;
use crate::render::Bitmap;
use image::{ImageReader, Limits};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{mpsc, Arc, Condvar, Mutex},
    thread,
};

struct Job {
    generation: u64,
    id: usize,
    path: Option<PathBuf>,
    fallback: Option<PathBuf>,
    icon: Option<PathBuf>,
    source: Source,
    kind: Kind,
    edge: u32,
}
type Pixels = (u32, u32, Vec<u8>);
type Loaded = Option<(Pixels, bool, Option<Pixels>)>;

// The four premultiplied BGRA channels can be filtered independently.
// Downsample on the decode worker so the UI only stretches a small bitmap.
fn backdrop((w, h, data): &Pixels) -> Option<Pixels> {
    let src = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(*w, *h, data.as_slice())?;
    let small = image::imageops::thumbnail(&src, 80, 45);
    let soft = image::imageops::blur(&small, 5.);
    Some((soft.width(), soft.height(), soft.into_raw()))
}

struct Picture {
    bitmap: Rc<Bitmap>,
    backdrop: Option<Rc<Bitmap>>,
    icon: bool,
}

impl Job {
    fn load(&self, cache: &Path, online: bool) -> Loaded {
        let read = |path: &Path| decode(path, self.edge);
        // A linked image wins for its own role. Use the other role only as a fallback.
        self.path
            .as_deref()
            .and_then(read)
            .or_else(|| {
                self.source
                    .image(self.kind, cache, online)
                    .as_deref()
                    .and_then(read)
            })
            .or_else(|| self.fallback.as_deref().and_then(read))
            .map(|pixels| {
                let soft = if matches!(self.kind, Kind::Hero) {
                    backdrop(&pixels)
                } else {
                    None
                };
                (pixels, false, soft)
            })
            .or_else(|| {
                self.icon
                    .as_deref()
                    .and_then(read)
                    .map(|pixels| (pixels, true, None))
            })
    }
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    active: HashSet<usize>,
    closed: bool,
}

pub struct Artwork {
    online: Arc<std::sync::atomic::AtomicBool>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    received: mpsc::Receiver<(u64, usize, Loaded)>,
    generation: u64,
    visible: HashSet<usize>,
    cache: HashMap<usize, Option<Picture>>,
    pub requests: usize,
}

pub(crate) fn decode(path: &Path, edge: u32) -> Option<Pixels> {
    decode_reader(ImageReader::open(path).ok()?, edge)
}
pub fn decode_bytes(data: &[u8], edge: u32) -> Option<Pixels> {
    decode_reader(ImageReader::new(std::io::Cursor::new(data)), edge)
}
fn decode_reader<R: std::io::BufRead + std::io::Seek>(
    reader: ImageReader<R>,
    edge: u32,
) -> Option<Pixels> {
    let mut reader = reader.with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let thumb = if image.width().max(image.height()) > edge {
        image.thumbnail(edge, edge)
    } else {
        image
    };
    let (w, h) = (thumb.width(), thumb.height());
    let mut pixels = thumb.into_rgba8().into_raw();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        let alpha = pixel[3] as u16;
        if alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u16 * alpha + 127) / 255) as u8;
            }
        }
    }
    Some((w, h, pixels))
}

impl Artwork {
    pub fn set_online(&mut self, enabled: bool) {
        self.online
            .store(enabled, std::sync::atomic::Ordering::Release);
        self.clear();
    }
    pub fn new(directory: PathBuf, online: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (send, received) = mpsc::channel();
        let wake = Arc::new(wake);
        let online = Arc::new(std::sync::atomic::AtomicBool::new(online));
        for _ in 0..2 {
            let online = online.clone();
            let (queue, send, wake, cache) =
                (queue.clone(), send.clone(), wake.clone(), directory.clone());
            thread::spawn(move || loop {
                let (lock, ready) = &*queue;
                let mut state = lock.lock().unwrap();
                while !state.closed && state.jobs.is_empty() {
                    state = ready.wait(state).unwrap();
                }
                if state.closed {
                    break;
                }
                let job = state.jobs.pop_front().unwrap();
                state.active.insert(job.id);
                drop(state);
                let pixels = job.load(&cache, online.load(std::sync::atomic::Ordering::Acquire));
                if send.send((job.generation, job.id, pixels)).is_err() {
                    break;
                }
                wake();
            });
        }
        Self {
            online,
            queue,
            received,
            generation: 0,
            visible: HashSet::new(),
            cache: HashMap::new(),
            requests: 0,
        }
    }

    // Replace queued work on each viewport change. An in-flight decode can finish,
    // but its bitmap is discarded if the card has scrolled out of view.
    pub fn request(&mut self, games: &[Game], ids: &[usize]) {
        self.request_images(
            ids.iter()
                .map(|&id| (id, &games[id], games[id].image.as_ref(), Kind::Cover, 512)),
        );
    }

    pub fn featured(&mut self, games: &[Game], id: usize, logo: bool, visible: &[usize]) {
        let game = &games[id];
        let hero = game.hero.as_ref();
        self.request_images(
            [
                (hero_key(id), game, hero, Kind::Hero, 1920),
                (
                    logo_key(id),
                    game,
                    game.logo.as_ref().filter(|_| logo),
                    Kind::Logo,
                    800,
                ),
            ]
            .into_iter()
            .filter(|item| item.3 != Kind::Logo || logo)
            .chain(
                visible
                    .iter()
                    .map(|&i| (i, &games[i], games[i].image.as_ref(), Kind::Cover, 512)),
            ),
        );
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.visible.clear();
        self.cache.clear();
        let mut queue = self.queue.0.lock().unwrap();
        queue.jobs.clear();
        queue.active.clear();
    }

    fn request_images<'a>(
        &mut self,
        images: impl Iterator<Item = (usize, &'a Game, Option<&'a PathBuf>, Kind, u32)>,
    ) {
        let (lock, ready) = &*self.queue;
        let mut state = lock.lock().unwrap();
        self.visible.clear();
        state.jobs.clear();
        for (id, game, path, kind, edge) in images {
            self.visible.insert(id);
            if self.cache.contains_key(&id) || state.active.contains(&id) {
                continue;
            }
            let fallback = match kind {
                Kind::Cover => game.hero.as_ref(),
                Kind::Hero => game.image.as_ref(),
                Kind::Logo | Kind::Icon => None,
            };
            let icon = if kind == Kind::Logo {
                None
            } else {
                game.icon.as_ref()
            };
            if path.is_some()
                || fallback.is_some()
                || icon.is_some()
                || game.steam.is_some()
                || game.epic.is_some()
                || game.file.is_absolute()
            {
                state.jobs.push_back(Job {
                    generation: self.generation,
                    id,
                    path: path.cloned(),
                    fallback: fallback.cloned(),
                    icon: icon.cloned(),
                    source: Source {
                        file: game.file.clone(),
                        steam: game.steam.clone(),
                        epic: game.epic.clone(),
                        title: game.title.clone(),
                    },
                    kind,
                    edge,
                });
            } else {
                self.cache.insert(id, None);
            }
        }
        self.cache.retain(|id, _| self.visible.contains(id));
        ready.notify_all();
    }

    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        for (generation, id, pixels) in self.received.try_iter() {
            if generation != self.generation {
                continue;
            }
            self.queue.0.lock().unwrap().active.remove(&id);
            self.requests += 1;
            if self.visible.contains(&id) {
                self.cache.insert(
                    id,
                    pixels.map(|((w, h, data), icon, soft)| Picture {
                        backdrop: soft.map(|(w, h, data)| Bitmap::new(w, h, data)),
                        bitmap: Bitmap::new(w, h, data),
                        icon,
                    }),
                );
                changed = true;
            }
        }
        changed
    }

    pub fn ready(&self) -> bool {
        self.cache.len() == self.visible.len()
    }
    pub fn get(&self, id: usize) -> Option<&Bitmap> {
        self.cache.get(&id)?.as_ref().map(|p| p.bitmap.as_ref())
    }
    pub fn hero_ready(&self, id: usize) -> bool {
        self.cache.contains_key(&hero_key(id))
    }
    pub fn backdrop(&self, id: usize) -> Option<&Bitmap> {
        self.cache.get(&hero_key(id))?.as_ref()?.backdrop.as_deref()
    }
    pub fn retain_image(&self, id: usize) -> Option<Rc<Bitmap>> {
        self.cache.get(&id)?.as_ref().map(|p| p.bitmap.clone())
    }
    pub fn is_icon(&self, id: usize) -> bool {
        self.cache
            .get(&id)
            .and_then(Option::as_ref)
            .is_some_and(|p| p.icon)
    }
}

pub fn hero_key(id: usize) -> usize {
    usize::MAX - id * 2
}
pub fn logo_key(id: usize) -> usize {
    hero_key(id) - 1
}

impl Drop for Artwork {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap().closed = true;
        self.queue.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_artwork_takes_priority_independently_per_role() {
        let dir = std::env::temp_dir().join(crate::profile::new_id().unwrap());
        let local = dir.join("artwork");
        std::fs::create_dir_all(&local).unwrap();
        let cover = dir.join("my-cover.png");
        let hero = dir.join("my-hero.png");
        for (path, w) in [
            (&cover, 17),
            (&hero, 21),
            (&local.join("cover.png"), 32),
            (&local.join("hero.png"), 48),
        ] {
            image::RgbaImage::new(w, 10).save(path).unwrap();
        }
        let mut game = Game::from_record(&serde_json::json!({
            "id":"user","title":"Local","file":dir.join("game.exe"),
            "cover":crate::library::image_url(&cover)
        }))
        .unwrap();
        let mut art = Artwork::new(dir.clone(), false, || {});
        let read = |art: &mut Artwork, game: &Game| {
            art.clear();
            art.featured(std::slice::from_ref(game), 0, false, &[0]);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !art.ready() && std::time::Instant::now() < until {
                art.drain();
                thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(art.backdrop(0).unwrap().w, 80);
            (art.get(0).unwrap().w, art.get(hero_key(0)).unwrap().w)
        };
        assert_eq!(read(&mut art, &game), (17, 48));
        game.image = None;
        game.hero = Some(hero.clone());
        assert_eq!(read(&mut art, &game), (32, 21));
        game.image = Some(cover);
        assert_eq!(read(&mut art, &game), (17, 21));
    }
    #[test]
    fn stale_decode_cannot_replace_or_cancel_new_artwork() {
        let (send, received) = mpsc::channel();
        let mut art = Artwork {
            online: Default::default(),
            queue: Arc::new((Mutex::new(Queue::default()), Condvar::new())),
            received,
            generation: 0,
            visible: HashSet::new(),
            cache: HashMap::new(),
            requests: 0,
        };
        let mut game =
            Game::from_record(&serde_json::json!({"id":"a","file":"C:\\old.exe","title":"A"}))
                .unwrap();
        art.request(std::slice::from_ref(&game), &[0]);
        art.queue.0.lock().unwrap().active.insert(0);
        art.clear();
        game.file = "C:\\new.exe".into();
        art.request(&[game], &[0]);
        assert_eq!(art.queue.0.lock().unwrap().jobs.len(), 1);
        art.queue.0.lock().unwrap().active.insert(0);
        send.send((0, 0, None)).unwrap();
        assert!(!art.drain());
        assert!(!art.ready());
        assert!(art.queue.0.lock().unwrap().active.contains(&0));
        send.send((1, 0, None)).unwrap();
        assert!(art.drain() && art.ready());
    }
    #[test]
    fn missing_and_corrupt_files_use_placeholder() {
        assert!(decode(Path::new("missing-cover.png"), 512).is_none());
        assert!(decode(Path::new("Cargo.toml"), 512).is_none());
    }
}
