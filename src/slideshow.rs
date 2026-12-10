//! Slide show (port of `SlideShowView` + `SlideShowViewModel`).
//!
//! `SlideList` holds the pure navigation logic. `open` creates a
//! `SlideShowWindow` and wires its timer, decoder thread and key commands.

use crate::interval::TimerInterval;
use crate::preview;
use crate::SlideShowWindow;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

/// `filters` of the original, in the same order (matched case-insensitively).
/// "tiff" is included because the Windows pattern `*.tif` also matches it.
const FILTERS: &[&[&str]] = &[
    &["jpg"],
    &["jpeg"],
    &["png"],
    &["bmp"],
    &["gif"],
    &["cr2"],
    &["cr3"],
    &["nef"],
    &["tif", "tiff"],
    &["arw"],
    &["rw2"],
];

/// Largest side kept after decoding (keeps 1:1 zoom sharp for most photos).
const MAX_SLIDE_SIDE: u32 = 8192;

/// Port of `Utilities.GetAllFilesInFolder`: a stack based walk, files of each
/// folder grouped by filter and sorted by name.
pub fn scan_images(root: &Path) -> Vec<PathBuf> {
    let mut result = Vec::new();
    if !root.is_dir() {
        return result;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        let mut subdirs: Vec<PathBuf> = Vec::new();
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                subdirs.push(path);
            } else if let Some(ext) = path.extension() {
                files.push((ext.to_string_lossy().to_lowercase(), path));
            }
        }
        subdirs.sort();
        stack.extend(subdirs);
        for group in FILTERS {
            let mut matched: Vec<PathBuf> = files
                .iter()
                .filter(|(ext, _)| group.contains(&ext.as_str()))
                .map(|(_, p)| p.clone())
                .collect();
            matched.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            result.extend(matched);
        }
    }
    result
}

/// Navigation state of the view model (`Slides`, `SlideIndex`, `Forward`).
pub struct SlideList {
    pub root: PathBuf,
    pub slides: Vec<PathBuf>,
    pub index: i64,
    pub forward: bool,
}

impl SlideList {
    pub fn new(root: PathBuf, slides: Vec<PathBuf>) -> Self {
        SlideList { root, slides, index: -1, forward: true }
    }

    fn max(&self) -> i64 {
        self.slides.len() as i64 - 1
    }

    /// The index movement of `Show()`: one step in the current direction,
    /// wrapping at both ends. Returns the new index, `None` when empty.
    pub fn step(&mut self) -> Option<usize> {
        if self.slides.is_empty() {
            return None;
        }
        let max = self.max();
        self.index = if self.forward {
            if self.index >= max { 0 } else { self.index + 1 }
        } else if self.index <= 0 {
            max
        } else {
            self.index - 1
        };
        // After a jump the index can be out of range; the original crashed there.
        self.index = self.index.clamp(0, max);
        Some(self.index as usize)
    }

    /// Home: the next step shows the first slide.
    pub fn home(&mut self) {
        self.index = if self.forward { -1 } else { 1 };
    }

    /// End: the next step shows the last slide.
    pub fn end(&mut self) {
        self.index = if self.forward { self.max() - 1 } else { self.max() + 1 };
    }

    /// Keys 2/3/4: skip ahead; the following `step` shows the slide.
    pub fn jump(&mut self, n: i64) {
        self.index += n;
    }

    pub fn current(&self) -> Option<&PathBuf> {
        usize::try_from(self.index).ok().and_then(|i| self.slides.get(i))
    }

    /// `MoveToDirectory`: move the current image into `<root>/<sub>`.
    pub fn move_current(&mut self, sub: &str) -> anyhow::Result<PathBuf> {
        let src = self
            .current()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("No current image"))?;
        let dir = self.root.join(sub);
        std::fs::create_dir_all(&dir)?;
        let name = src.file_name().ok_or_else(|| anyhow::anyhow!("Invalid file name"))?;
        let dest = dir.join(name);
        if dest.exists() {
            anyhow::bail!("{} already exists", dest.display());
        }
        std::fs::rename(&src, &dest)?;
        self.slides[self.index as usize] = dest.clone();
        Ok(dest)
    }
}

// ---------------------------------------------------------------- session

fn session_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("vista-explorer").join("slideshow.conf"))
}

/// `SaveCurrentSession`.
pub fn save_session(folder: &Path, index: i64) {
    let Some(file) = session_file() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, format!("folder={}\nindex={}\n", folder.display(), index));
}

/// `RestorePreviousSession`: the last folder and slide index.
pub fn load_session() -> Option<(PathBuf, i64)> {
    parse_session(&std::fs::read_to_string(session_file()?).ok()?)
}

fn parse_session(text: &str) -> Option<(PathBuf, i64)> {
    let mut folder = None;
    let mut index = 0;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("folder=") {
            folder = Some(PathBuf::from(v));
        } else if let Some(v) = line.strip_prefix("index=") {
            index = v.trim().parse().unwrap_or(0);
        }
    }
    folder.map(|f| (f, index))
}

// ---------------------------------------------------------------- decoding

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Transform {
    None,
    FlipHorizontal,
    Rotate(i32),
}

struct DecodeRequest {
    generation: u64,
    path: PathBuf,
    transform: Transform,
}

type Decoded = Result<(SharedPixelBuffer<Rgba8Pixel>, u32, u32), String>;

/// Decoder thread; only the latest request is decoded.
struct Decoder {
    tx: mpsc::Sender<DecodeRequest>,
    generation: Arc<AtomicU64>,
}

impl Decoder {
    fn new(win: slint::Weak<SlideShowWindow>) -> Self {
        let (tx, rx) = mpsc::channel::<DecodeRequest>();
        let generation = Arc::new(AtomicU64::new(0));
        let gen = generation.clone();
        std::thread::spawn(move || {
            while let Ok(mut req) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                if gen.load(Ordering::SeqCst) != req.generation {
                    continue;
                }
                let result: Decoded = preview::open_image(&req.path)
                    .map(|img| {
                        let (w, h) = (img.width(), img.height());
                        let img = match req.transform {
                            Transform::None => img,
                            Transform::FlipHorizontal => img.fliph(),
                            Transform::Rotate(90) => img.rotate90(),
                            Transform::Rotate(_) => img.rotate270(),
                        };
                        (preview::to_pixel_buffer(img, MAX_SLIDE_SIDE), w, h)
                    })
                    .map_err(|e| e.to_string());
                let gen = gen.clone();
                let my = req.generation;
                if win
                    .upgrade_in_event_loop(move |win| {
                        if gen.load(Ordering::SeqCst) == my {
                            apply_decoded(&win, result);
                        }
                    })
                    .is_err()
                {
                    break; // event loop gone
                }
            }
        });
        Decoder { tx, generation }
    }

    fn request(&self, path: PathBuf, transform: Transform) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(DecodeRequest { generation, path, transform });
    }
}

fn apply_decoded(win: &SlideShowWindow, result: Decoded) {
    match result {
        Ok((buf, w, h)) => {
            win.set_slide(Image::from_rgba8(buf));
            win.set_has_slide(true);
            win.set_pixel_size(format!("{w} x {h}").into());
        }
        Err(e) => {
            win.set_slide(Image::default());
            win.set_has_slide(false);
            win.set_pixel_size(Default::default());
            let status = format!("{}\n\nCannot display this image: {e}", win.get_status());
            win.set_status(status.into());
        }
    }
}

// ---------------------------------------------------------------- window

struct Show {
    id: u64,
    win: SlideShowWindow,
    list: SlideList,
    running: bool,
    interval: TimerInterval,
    timer: slint::Timer,
    decoder: Decoder,
}

thread_local! {
    /// Open slide shows; an entry keeps its window and timer alive.
    static SHOWS: RefCell<Vec<Rc<RefCell<Show>>>> = const { RefCell::new(Vec::new()) };
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Show {
    fn set_status(&self, s: String) {
        self.win.set_status(s.into());
    }

    fn append_status(&self, s: &str) {
        self.set_status(format!("{}{s}", self.win.get_status()));
    }

    fn update_badge(&self) {
        self.win.set_running(self.running);
        self.win.set_speed(format_speed(&self.interval).into());
    }

    /// `Show()`: step and load the slide.
    fn show(&mut self) {
        let Some(i) = self.list.step() else { return };
        let path = self.list.slides[i].clone();
        self.set_status(format!("{} / {} - {}", i + 1, self.list.slides.len(), path.display()));
        self.decoder.request(path, Transform::None);
    }

    fn transform(&mut self, t: Transform) {
        if let Some(path) = self.list.current().cloned() {
            self.decoder.request(path, t);
        }
    }

    fn start(&mut self, me: Weak<RefCell<Show>>) {
        if self.running {
            return;
        }
        self.list.forward = true;
        self.show();
        self.timer.start(slint::TimerMode::Repeated, self.interval.get(), move || {
            if let Some(show) = me.upgrade() {
                show.borrow_mut().show();
            }
        });
        self.running = true;
        self.update_badge();
    }

    fn stop(&mut self) {
        if self.running {
            self.timer.stop();
            self.running = false;
            self.update_badge();
        }
    }

    fn change_speed(&mut self, faster: bool) {
        if faster {
            self.interval.faster();
        } else {
            self.interval.slower();
        }
        if self.running {
            self.timer.set_interval(self.interval.get());
        }
        self.append_status(&self.interval.to_string());
        self.update_badge();
    }

    fn move_to(&mut self, sub: &str) {
        self.stop();
        if let Err(e) = self.list.move_current(sub) {
            self.set_status(format!("Move failed: {e}"));
            return;
        }
        self.list.forward = true;
        self.show();
    }

    /// M / Z: size the window to the screen height with the image aspect ratio.
    fn fit_to_screen(&self, middle: bool) {
        use slint::winit_030::WinitWindowAccessor;
        let img = self.win.get_slide().size();
        if img.width == 0 || img.height == 0 {
            return;
        }
        let window = self.win.window();
        let screen = window.with_winit_window(|w| {
            w.current_monitor().map(|m| m.size().to_logical::<f32>(m.scale_factor()))
        });
        let Some(Some(screen)) = screen else { return };
        let height = screen.height - 80.0; // room for the panel and title bar
        let width = (40.0 + img.width as f32 * height / img.height as f32).min(screen.width);
        window.set_fullscreen(false);
        window.set_maximized(false);
        window.set_size(slint::LogicalSize::new(width, height));
        let x = if middle { (screen.width - width) / 2.0 } else { 0.0 };
        window.set_position(slint::LogicalPosition::new(x, 0.0)); // ignored on Wayland
    }

    fn close(&mut self) {
        self.stop();
        save_session(&self.list.root, self.list.index);
        let _ = self.win.hide();
        let id = self.id;
        // Drop the window outside of its own callback.
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            SHOWS.with(|s| s.borrow_mut().retain(|show| show.borrow().id != id));
        });
    }

    fn command(&mut self, cmd: &str, me: Weak<RefCell<Show>>) {
        match cmd {
            "left" | "right" => {
                self.list.forward = cmd == "right";
                if !self.running {
                    self.show();
                }
            }
            "space" => {
                if self.running {
                    self.stop();
                } else {
                    self.show();
                }
            }
            "n" => {
                if !self.running {
                    self.show();
                }
            }
            "home" => self.list.home(),
            "end" => self.list.end(),
            "jump10" | "jump100" | "jump1000" => {
                self.list.jump(cmd[4..].parse().unwrap_or(0));
                self.show();
            }
            "d" => self.move_to("d"),
            "s" => self.move_to("s"),
            "h" => self.transform(Transform::FlipHorizontal),
            "l" => self.transform(Transform::Rotate(-90)),
            "r" => self.transform(Transform::Rotate(90)),
            "f5" => self.start(me),
            "p" => {
                self.stop();
                let size = self.win.get_pixel_size();
                if !size.is_empty() {
                    self.append_status(&format!("  {size}"));
                }
            }
            "faster" => self.change_speed(true),
            "slower" => self.change_speed(false),
            "stop" => self.stop(),
            "m" => self.fit_to_screen(true),
            "z" => self.fit_to_screen(false),
            "f11" => {
                let w = self.win.window();
                w.set_fullscreen(!w.is_fullscreen());
            }
            "esc" => self.close(),
            _ => {}
        }
    }
}

fn format_speed(t: &TimerInterval) -> String {
    let d = t.get();
    if d.as_millis() >= 1000 && d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{} ms", d.as_millis())
    }
}

/// Open a slide show of `root` (sets `RootFolder`). With `start_index` the
/// show resumes at that slide (`RestorePreviousSession`).
pub fn open(root: PathBuf, start_index: Option<i64>) -> anyhow::Result<()> {
    let win = SlideShowWindow::new()?;
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let show = Rc::new(RefCell::new(Show {
        id,
        decoder: Decoder::new(win.as_weak()),
        win: win.clone_strong(),
        list: SlideList::new(root.clone(), Vec::new()),
        running: false,
        interval: TimerInterval::new(6),
        timer: slint::Timer::default(),
    }));

    {
        let me = Rc::downgrade(&show);
        win.on_command(move |cmd| {
            if let Some(show) = me.upgrade() {
                show.borrow_mut().command(cmd.as_str(), me.clone());
            }
        });
    }
    {
        let me = Rc::downgrade(&show);
        win.window().on_close_requested(move || {
            if let Some(show) = me.upgrade() {
                show.borrow_mut().close();
            }
            slint::CloseRequestResponse::HideWindow
        });
    }

    {
        let s = show.borrow();
        s.set_status(format!("Retrieving images on directory {}", root.display()));
        s.update_badge();
    }
    win.show()?;
    SHOWS.with(|s| s.borrow_mut().push(show.clone()));

    // `RetrieveImages` on a background thread, then `Start()`.
    std::thread::spawn(move || {
        let slides = scan_images(&root);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(show) = SHOWS.with(|s| s.borrow().iter().find(|x| x.borrow().id == id).cloned()) else {
                return;
            };
            let me = Rc::downgrade(&show);
            let mut s = show.borrow_mut();
            if slides.is_empty() {
                s.set_status(format!("No images found in folder {}", root.display()));
                return;
            }
            s.list.slides = slides;
            // start() steps forward once, so begin one before the wanted slide.
            s.list.index = start_index.map_or(-1, |i| i - 1);
            s.start(me);
        });
    });
    Ok(())
}

/// Save every open slide show (used when the application quits).
pub fn save_all() {
    SHOWS.with(|s| {
        for show in s.borrow().iter() {
            let show = show.borrow();
            save_session(&show.list.root, show.list.index);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> SlideList {
        SlideList::new(PathBuf::from("/r"), (0..n).map(|i| PathBuf::from(format!("/r/{i}.jpg"))).collect())
    }

    #[test]
    fn step_wraps_both_ways() {
        let mut l = list(3);
        let fwd: Vec<_> = (0..4).map(|_| l.step().unwrap()).collect();
        assert_eq!(fwd, [0, 1, 2, 0]);
        l.forward = false;
        let back: Vec<_> = (0..3).map(|_| l.step().unwrap()).collect();
        assert_eq!(back, [2, 1, 0]);
        assert_eq!(list(0).step(), None);
    }

    #[test]
    fn home_end_and_jump() {
        let mut l = list(5);
        l.end();
        assert_eq!(l.step(), Some(4));
        l.home();
        assert_eq!(l.step(), Some(0));
        l.forward = false;
        l.end();
        assert_eq!(l.step(), Some(4));
        l.home();
        assert_eq!(l.step(), Some(0));
        // jump past the end: forward wraps to the start, backward is clamped
        l.forward = true;
        l.index = 1;
        l.jump(10);
        assert_eq!(l.step(), Some(0));
        l.forward = false;
        l.index = 1;
        l.jump(10);
        assert_eq!(l.step(), Some(4));
        l.index = 1;
        l.forward = true;
        l.jump(2);
        assert_eq!(l.step(), Some(4));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vista-slides-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn scan_order_and_filters() {
        let d = temp_dir("scan");
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        for f in ["z.png", "b.JPG", "a.jpg", "c.jpeg", "notes.txt", "x.tiff", "a/1.jpg", "b/2.png"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let names: Vec<String> = scan_images(&d)
            .iter()
            .map(|p| p.strip_prefix(&d).unwrap().display().to_string())
            .collect();
        // root first (jpg group, jpeg, png, tif), then the stack pops "b" before "a"
        assert_eq!(names, ["a.jpg", "b.JPG", "c.jpeg", "z.png", "x.tiff", "b/2.png", "a/1.jpg"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn move_current_into_subfolder() {
        let d = temp_dir("move");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("sub/p.jpg"), b"x").unwrap();
        let mut l = SlideList::new(d.clone(), scan_images(&d));
        l.step();
        let dest = l.move_current("d").unwrap();
        assert_eq!(dest, d.join("d/p.jpg"));
        assert!(dest.exists() && !d.join("sub/p.jpg").exists());
        assert_eq!(l.slides[0], dest);
        // moving onto an existing name is refused
        std::fs::write(d.join("sub/p.jpg"), b"y").unwrap();
        l.slides[0] = d.join("sub/p.jpg");
        assert!(l.move_current("d").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn session_roundtrip() {
        assert_eq!(parse_session("folder=/a b/c\nindex=12\n"), Some((PathBuf::from("/a b/c"), 12)));
        assert_eq!(parse_session("index=3"), None);
    }
}
