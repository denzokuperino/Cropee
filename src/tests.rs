use crate::editor::Zone;
use crate::{
    editor::Editor,
    media::{Crop, Tools},
    preview::*,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_reactor::WindowSize;

fn inputs() -> (Tools, PathBuf) {
    let dir = PathBuf::from(std::env::var_os("CROPEE_TEST_DIR").unwrap());
    (Tools::locate().unwrap(), dir.join("Видео • тест 01.mp4"))
}

#[test]
#[ignore = "Needs generated video clips"]
fn video_decoder() {
    let (tools, path) = inputs();
    let v = tools.probe(&path).unwrap();

    let strip = Strip::load(tools.clone(), v.clone());
    for i in 0..THUMB_COUNT {
        let (id, frame) = strip.rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert_eq!(i, id);
        assert_eq!(frame.len(), THUMB_SIZE[0] * THUMB_SIZE[1] * 3);
    }
    let mut decoder = Preview::launch(&tools, &v, 1.25, 2.25, true, false).unwrap();
    let then = Instant::now();
    let mut frames = 0;
    while then.elapsed().as_secs() < 4 && decoder.shown < 25 {
        if let Some(rgb) = decoder.receive().unwrap() {
            assert_eq!(rgb.len(), 854 * 480 * 4);
            frames += 1;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(frames > 12 && decoder.shown >= 25);
    assert!(decoder.time() > 2.0);
    drop(decoder);
    let mut end = Preview::launch(&tools, &v, 8., 8., false, false).unwrap();
    let then = Instant::now();
    while end.receive().unwrap().is_none() {
        assert!(then.elapsed().as_secs() < 5);
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[test]
#[ignore = "Needs generated video clips"]
fn gestures() {
    let (tools, path) = inputs();
    let v = tools.probe(&path).unwrap();
    let mut ed = Editor::new(v, &tools, true);
    let size = WindowSize {
        width: 872.,
        height: 720.,
    };
    let mut drag = |a: f64, b: f64| {
        ed.pointer(&tools, size, Zone::Timeline, 0, a, 44.);
        ed.pointer(&tools, size, Zone::Timeline, 1, b, 44.);
        ed.pointer(&tools, size, Zone::Timeline, 2, b, 44.);
    };
    drag(9., 209.);
    drag(823., 623.);
    drag(380., 416.);
    assert_eq!((ed.begin, ed.pos, ed.end), (2., 4., 6.));
    ed.cropping = true;
    ed.pointer(&tools, size, Zone::Stage, 0, 1., 1.);
    ed.pointer(&tools, size, Zone::Stage, 2, 90., 52.);
    let [x, y, w, h] = ed.crop.pixels(ed.v.w, ed.v.h);
    assert!(x > 50 && y > 30 && w < 820 && h < 460);
    ed.reset();
    assert_eq!(ed.crop, Crop::default());
    assert_eq!((ed.begin, ed.pos, ed.end), (0., 0., 8.));
}

#[test]
#[ignore = "Needs generated audio clips"]
fn audio_export() {
    use crate::export::Plan;
    use crate::media::{Stamp, extension};
    use std::{
        fs,
        sync::atomic::{AtomicBool, AtomicU32},
    };
    let (tools, path) = inputs();
    let dir = path.parent().unwrap();
    let progress = AtomicU32::new(0);
    let cancel = AtomicBool::new(false);
    for src in ["wav", "mp3"] {
        let input = dir.join(format!("Звуковой тест.{src}"));
        let video = tools.probe(&input).unwrap();
        let original = fs::read(&input).unwrap();
        let spec = video.sound.as_ref().unwrap();
        assert_eq!((spec.rate, spec.channels), (48000, 2));
        let mut ed = Editor::new(video.clone(), &tools, true);
        let wave = ed.wave.as_mut().unwrap();
        let then = Instant::now();
        while wave.loading {
            wave.poll();
            assert!(then.elapsed().as_secs() < 5);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!wave.failed);
        for to in ["wav", "mp3"] {
            let dest = dir.join(format!("audio-{src}.{to}"));
            let plan = Plan {
                tools: tools.clone(),
                video: video.clone(),
                dest: dest.clone(),
                original: Stamp::read(&dest).ok(),
                start: 1.23,
                end: 5.67,
                crop: Crop::default(),
            };
            plan.run(&progress, &cancel).unwrap();
            let trimmed = tools.probe(&dest).unwrap();
            assert!((trimmed.duration - 4.44).abs() < 0.06);
            assert_eq!(extension(&trimmed.path), to);
            if src == "wav" && to == "wav" {
                assert_eq!(trimmed.sound.unwrap().codec, "pcm_s24le");
                let pcm = |file: &std::path::Path| {
                    tools
                        .ff()
                        .arg("-i")
                        .arg(file)
                        .args(["-f", "s24le", "pipe:1"])
                        .output()
                        .unwrap()
                        .stdout
                };
                let index = |hundredths: usize| hundredths * 480 * 2 * 3;
                assert_eq!(pcm(&dest).len(), index(444));
                assert!(pcm(&dest) == pcm(&input)[index(123)..index(567)]);
            }
        }
        assert_eq!(fs::read(&input).unwrap(), original);
        let dest = dir.join(format!("replace-audio.{src}"));
        fs::copy(&input, &dest).unwrap();
        let plan = Plan {
            tools: tools.clone(),
            video: tools.probe(&dest).unwrap(),
            dest: dest.clone(),
            original: Stamp::read(&dest).ok(),
            start: 1.2,
            end: 3.2,
            crop: Crop::default(),
        };
        plan.run(&progress, &cancel).unwrap();
        assert!((tools.probe(&dest).unwrap().duration - 2.).abs() < 0.06);
    }
}

#[test]
#[ignore = "Needs a Windows audio device and a silence fixture"]
fn audio_preview() {
    let (tools, path) = inputs();
    let v = tools.probe(&path.with_file_name("silence.wav")).unwrap();
    let mut d = Preview::launch(&tools, &v, 0.2, 1.5, true, true).unwrap();
    let then = Instant::now();
    while d.start.is_none() {
        d.receive().expect("Failed to open audio device");
        assert!(then.elapsed().as_secs() < 5);
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert!(d.time() >= 0.4);
}

mod native_playback {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use windows_reactor::*;
    static FRAMES: AtomicUsize = AtomicUsize::new(0);
    static BINDS: AtomicUsize = AtomicUsize::new(0);
    struct Check {
        preview: Preview,
        surface: crate::surface::Surface,
        timer: ComponentTimer,
        start: Instant,
        last: Option<Vec<u8>>,
    }
    impl Component for Check {
        type Input = PathBuf;
        type Message = ();
        fn create(path: &PathBuf, c: &ComponentContext<Self>) -> Self {
            let tools = Tools::locate().unwrap();
            let v = tools.probe(path).unwrap();
            Self {
                preview: Preview::launch(&tools, &v, 0., 3., true, false).unwrap(),
                surface: Default::default(),
                timer: c.set_timeout(Duration::from_millis(25), ()),
                start: Instant::now(),
                last: None,
            }
        }
        fn update(&mut self, _: (), c: &ComponentContext<Self>) {
            self.surface.bind();
            if let Ok(Some(frame)) = self.preview.receive() {
                if let Err(err) = self.surface.present(self.preview.size, &frame) {
                    eprintln!("WriteableBitmap error: {:?}", err);
                    let _ = c.close_window();
                    return;
                }
                if self.last.as_ref() != Some(&frame) {
                    FRAMES.fetch_add(1, SeqCst);
                }
                self.last = Some(frame);
            }
            if FRAMES.load(SeqCst) >= 45 || self.start.elapsed() > Duration::from_secs(6) {
                BINDS.store(self.surface.binds.get(), SeqCst);
                let _ = c.close_window();
                return;
            }
            self.timer = c.set_timeout(Duration::from_millis(12), ());
        }
        fn view(&self, _: &PathBuf, c: &mut ViewContext<Self>) -> View {
            c.window_visuals(WindowVisuals::new().client_size(440., 290.));
            c.window_frame(
                "Cropee • Проверка воспроизведения",
                Image::new()
                    .stretch(Stretch::Uniform)
                    .element_ref(&self.surface.target),
            )
        }
    }
    #[test]
    #[ignore = "Opens a short native WinUI playback window on Windows"]
    fn single_video_surface() {
        let (_, path) = inputs();
        App::run_component::<Check>(path).unwrap();
        println!(
            "Unique frames: {}. Native source attachments: {}",
            FRAMES.load(SeqCst),
            BINDS.load(SeqCst)
        );
        assert!(FRAMES.load(SeqCst) >= 35);
        assert_eq!(BINDS.load(SeqCst), 1);
    }
}
