#![windows_subsystem = "windows"]
mod editor;
mod export;
mod media;
mod preview;
mod shell;
mod surface;
#[cfg(test)]
mod tests;
mod ui;
mod waveform;

use editor::{Editor, Zone};
use export::{Job, Plan};
use media::{Stamp, Tools, Video, extension};
use raw_window_handle::{
    HandleError, HasDisplayHandle, HasWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use std::{
    path::PathBuf,
    sync::{atomic::Ordering::*, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows_reactor::*;
struct Owner(std::num::NonZeroIsize);
impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        Ok(unsafe {
            raw_window_handle::WindowHandle::borrow_raw(Win32WindowHandle::new(self.0).into())
        })
    }
}
impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, HandleError> {
        Ok(unsafe {
            raw_window_handle::DisplayHandle::borrow_raw(WindowsDisplayHandle::new().into())
        })
    }
}
fn dialog(h: WindowHandle<'_>) -> rfd::FileDialog {
    rfd::FileDialog::new().set_parent(&Owner(
        std::num::NonZeroIsize::new(h.as_raw() as isize).unwrap(),
    ))
}

#[derive(Clone)]
enum Msg {
    Tick,
    Size(WindowSize),
    Open,
    File(Option<PathBuf>),
    Copy,
    Destination(Option<PathBuf>),
    AskReplace,
    CloseDialog(ContentDialogResult),
    Help,
    Menu,
    Cancel,
    Play,
    Step(i32, bool),
    Mute,
    Mark(bool),
    Reset,
    Crop,
    Jump(bool),
    Pointer(Zone, u8, f64, f64),
    ClearCrop,
    Nothing,
}
enum Dialog {
    Help,
    Replace,
    Error(String),
}
struct Cropee {
    tools: Tools,
    editor: Option<Editor>,
    size: WindowSize,
    timer: Option<ComponentTimer>,
    loading: Option<mpsc::Receiver<Result<Video, String>>>,
    job: Option<Job>,
    popup: Option<Dialog>,
    menu: bool,
    notice: Option<(Instant, String)>,
    in_picker: bool,
}
impl Drop for Cropee {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Release);
            let _ = j.rx.recv_timeout(Duration::from_secs(3));
        }
    }
}
impl Cropee {
    fn open(&mut self, path: PathBuf) {
        if let Some(e) = &mut self.editor {
            e.pause();
        }
        let (tx, rx) = mpsc::channel();
        self.loading = Some(rx);
        let tools = self.tools.clone();
        thread::spawn(move || {
            let _ = tx.send(tools.probe(&path));
        });
    }
    fn error(&mut self, s: impl Into<String>) {
        self.popup = Some(Dialog::Error(s.into()));
    }
    fn notice(&mut self, s: impl Into<String>) {
        self.notice = Some((Instant::now(), s.into()));
    }
    fn save(&mut self, mut path: PathBuf, replace: bool) {
        let Some(e) = &mut self.editor else { return };
        let audio = e.audio();
        if !replace {
            if path.extension().is_none() {
                path.set_extension(if audio {
                    extension(&e.v.path)
                } else {
                    "mp4".into()
                });
            }
            if path == e.v.path
                || (path.exists() && path.canonicalize().ok() == e.v.path.canonicalize().ok())
            {
                self.error("Для копии нужно другое имя. Для перезаписи нажмите «С заменой».");
                return;
            }
            let ext = extension(&path);
            if audio && !matches!(ext.as_str(), "mp3" | "wav") {
                self.error("Выберите расширение MP3 или WAV.");
                return;
            }
            if !audio && !matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi") {
                self.error("Выберите расширение MP4, MKV, MOV, WebM или AVI.");
                return;
            }
        }
        e.pause();
        e.cropping = false;
        self.notice = None;
        self.job = Some(Job::spawn(Plan {
            tools: self.tools.clone(),
            video: e.v.clone(),
            original: Stamp::read(&path).ok(),
            dest: path,
            start: e.begin,
            end: e.end,
            crop: e.crop,
        }));
    }
    fn tick(&mut self) {
        if let Some(rx) = &self.loading
            && let Ok(result) = rx.try_recv()
        {
            self.loading = None;
            match result {
                Ok(v) => {
                    let muted = self.editor.as_ref().is_some_and(|e| e.muted);
                    self.editor = Some(Editor::new(v, &self.tools, muted))
                }
                Err(e) => self.error(e),
            }
        }
        if let Some(job) = &self.job
            && let Ok(result) = job.rx.try_recv()
        {
            let replace = job.replace;
            self.job = None;
            match result {
                Ok(path) if replace => {
                    self.open(path);
                    self.notice("Файл заменён");
                }
                Ok(path) => self.notice(format!(
                    "Копия сохранена   ·   {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
                Err(s) if s == export::CANCELLED => self.notice(s),
                Err(s) => self.error(s),
            }
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed().as_secs() >= 4)
        {
            self.notice = None;
        }
        if let Some(e) = &mut self.editor {
            e.poll(&self.tools);
        }
    }
    fn schedule(&mut self, c: &ComponentContext<Self>) {
        if self.timer.is_some() {
            return;
        }
        let active = self.editor.as_ref().is_some_and(Editor::busy);
        let ms = if active {
            15
        } else if self.loading.is_some() || self.job.is_some() {
            50
        } else if self.notice.is_some() {
            180
        } else {
            return;
        };
        self.timer = Some(c.set_timeout(Duration::from_millis(ms), Msg::Tick));
    }
    fn command(&mut self, m: Msg, c: &ComponentContext<Self>) {
        use Msg::*;
        if let Size(size) = m {
            if size.width > 300. && size.height > 300. {
                self.size = size
            }
            return;
        }
        if matches!(m, Tick) {
            self.timer = None;
            self.tick();
            return;
        }
        if matches!(m, Cancel) {
            if let Some(j) = &self.job {
                j.cancel.store(true, Release);
            }
            return;
        }
        if self.job.is_some() || self.loading.is_some() {
            return;
        }
        if self.popup.is_some() && !matches!(m, CloseDialog(_) | Menu) {
            return;
        }
        if self.in_picker && !matches!(m, Destination(_) | File(_)) {
            return;
        }
        match m {
            Open => {
                if let Some(e) = &mut self.editor {
                    e.pause()
                }
                self.in_picker = c.run_window(|h| {
                    File(
                        dialog(h)
                            .set_title("Открыть файл")
                            .add_filter("Видео и аудио", media::EXTENSIONS)
                            .add_filter("Аудио", &["mp3", "wav"])
                            .add_filter("Все файлы", &["*"])
                            .pick_file(),
                    )
                });
            }
            File(path) => {
                self.in_picker = false;
                if let Some(path) = path {
                    self.notice = None;
                    self.open(path);
                }
            }
            Copy => {
                let Some(e) = &mut self.editor else { return };
                e.pause();
                let src = e.v.path.clone();
                let audio = e.audio();
                self.in_picker = c.run_window(move |h| {
                    let d = dialog(h)
                        .set_title("Сохранить копию")
                        .set_directory(src.parent().unwrap_or(std::path::Path::new(".")))
                        .set_file_name(format!(
                            "{} — фрагмент",
                            src.file_stem().unwrap_or_default().to_string_lossy()
                        ));
                    let d = if audio {
                        if extension(&src) == "wav" {
                            d.add_filter("WAV · PCM", &["wav"])
                                .add_filter("MP3", &["mp3"])
                        } else {
                            d.add_filter("MP3", &["mp3"])
                                .add_filter("WAV · PCM", &["wav"])
                        }
                    } else {
                        d.add_filter("MP4 · H.264", &["mp4"])
                            .add_filter("Matroska · H.264", &["mkv"])
                            .add_filter("MOV · H.264", &["mov"])
                            .add_filter("WebM · VP9", &["webm"])
                            .add_filter("AVI · MPEG-4", &["avi"])
                    };
                    Destination(d.save_file())
                });
            }
            Destination(path) => {
                self.in_picker = false;
                if let Some(path) = path {
                    self.save(path, false)
                }
            }
            AskReplace => {
                let Some(e) = &mut self.editor else { return };
                e.pause();
                if e.begin == 0. && e.end == e.v.duration && e.crop == media::Crop::default() {
                    self.notice("Сначала выберите фрагмент.");
                    return;
                }
                if !export::OUTPUTS.contains(&extension(&e.v.path).as_str()) {
                    self.error("Этот формат доступен для чтения. Сохраните копию в MP4 или MKV.");
                    return;
                }
                self.popup = Some(Dialog::Replace);
            }
            CloseDialog(result) => {
                if matches!(self.popup.take(), Some(Dialog::Replace))
                    && result == ContentDialogResult::Primary
                    && let Some(e) = &self.editor
                {
                    self.save(e.v.path.clone(), true)
                }
            }
            Help => {
                if let Some(e) = &mut self.editor {
                    e.pause()
                }
                self.popup = Some(Dialog::Help);
            }
            Menu => match shell::set_menu(!self.menu) {
                Ok(()) => self.menu = !self.menu,
                Err(e) => self.error(e.to_string()),
            },
            _ => {
                let Some(e) = &mut self.editor else { return };
                match m {
                    Play => e.play(&self.tools),
                    Mute => e.mute(&self.tools),
                    Reset => e.reset(),
                    Crop if !e.audio() => e.cropping = !e.cropping,
                    ClearCrop => e.crop = media::Crop::default(),
                    Jump(start) => e.seek(if start { e.begin } else { e.end }),
                    Step(dir, shift) => {
                        e.seek(e.pos + dir as f64 * if shift { 1. } else { e.v.step() })
                    }
                    Mark(start) => e.mark(start, e.pos),
                    Pointer(zone, phase, x, y) => {
                        e.pointer(&self.tools, self.size, zone, phase, x, y)
                    }
                    _ => {}
                }
            }
        }
    }
}
impl Component for Cropee {
    type Input = Option<PathBuf>;
    type Message = Msg;
    fn create(input: &Self::Input, c: &ComponentContext<Self>) -> Self {
        let mut app = Self {
            tools: Tools::locate().unwrap(),
            editor: None,
            size: WindowSize {
                width: 1080.,
                height: 730.,
            },
            timer: None,
            loading: None,
            job: None,
            popup: None,
            menu: shell::installed(),
            notice: None,
            in_picker: false,
        };
        if let Some(path) = input {
            app.open(path.clone());
            app.schedule(c);
        }
        app
    }
    fn update(&mut self, m: Msg, c: &ComponentContext<Self>) {
        self.command(m, c);
        self.schedule(c);
    }
    fn view(&self, _: &Self::Input, c: &mut ViewContext<Self>) -> View {
        self.layout(c)
    }
}
fn main() {
    let arg = std::env::args_os().nth(1);
    if matches!(
        arg.as_deref().and_then(|x| x.to_str()),
        Some("--install-menu" | "--remove-menu")
    ) {
        if shell::set_menu(arg.unwrap() == "--install-menu").is_err() {
            std::process::exit(1)
        }
        return;
    }
    let result = Tools::locate().and_then(|_| {
        App::run_component::<Cropee>(arg.map(PathBuf::from))
            .map_err(|e| format!("Не удалось открыть окно WinUI. {e:?}"))
    });
    if let Err(e) = result {
        rfd::MessageDialog::new()
            .set_title("Cropee")
            .set_description(e)
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
