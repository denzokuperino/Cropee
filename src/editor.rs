use crate::{
    media::{Crop, Tools, Video},
    preview::{Preview, Strip, THUMB_COUNT, THUMB_SIZE},
    waveform::Waveform,
};
use std::time::{Duration, Instant};
use windows_reactor::{EncodedImage, WindowSize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone {
    Timeline,
    Stage,
}
#[derive(Clone, Copy, Debug)]
enum Drag {
    Start(f64),
    End(f64),
    Seek,
    Frame {
        point: (f64, f64),
        crop: Crop,
        x: i8,
        y: i8,
    },
}
pub struct Editor {
    pub surface: crate::surface::Surface,
    pub v: Video,
    pub pos: f64,
    pub begin: f64,
    pub end: f64,
    pub muted: bool,
    pub crop: Crop,
    pub cropping: bool,
    pub img: Option<EncodedImage>,
    pub strip_image: Option<EncodedImage>,
    pub error: Option<String>,
    pub wave: Option<Waveform>,
    strip: Option<Strip>,
    pixels: Vec<u8>,
    decoder: Option<Preview>,
    drag: Option<Drag>,
    last: Instant,
    pending: bool,
}
pub const FOOT: f64 = 220.;
pub const HEADER: f64 = 48.;
pub const MARGIN: f64 = 36.;
pub const TH: f64 = 60.;

pub fn bmp(w: usize, h: usize, rgb: &[u8]) -> EncodedImage {
    // WinUI can read top-down 32-bit DIBs without a PNG/JPEG encode step.
    let n = 54 + 4 * w * h;
    let mut out = vec![0u8; n];
    out[..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, n as i32),
        (10, 54),
        (14, 40),
        (18, w as i32),
        (22, -(h as i32)),
        (26, 0x00200001),
    ] {
        out[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (s, d) in rgb.chunks_exact(3).zip(out[54..].chunks_exact_mut(4)) {
        d.copy_from_slice(&[s[2], s[1], s[0], 255]);
    }
    EncodedImage::new(out)
}
fn graph(peaks: &[f32], small: bool) -> EncodedImage {
    let (w, h, gap) = if small { (1728, 96, 4) } else { (1920, 480, 6) };
    let mut rgb = vec![0; w * h * 3];
    for x in 0..w {
        let i = x / gap;
        let bars = w / gap;
        let range = i * peaks.len() / bars..(i + 1) * peaks.len() / bars;
        let level = peaks[range].iter().copied().fold(0f32, f32::max);
        let height = (level * h as f32 * 0.445) as usize;
        for y in 0..h {
            let c = if x % gap < gap - 2 && y.abs_diff(h / 2) <= height.max(1) {
                if small {
                    [176, 205, 225]
                } else {
                    [108, 201, 246]
                }
            } else if x % (w / 10) == 0 || y == h / 2 {
                [46, 52, 60]
            } else {
                [23, 27, 33]
            };
            let n = (y * w + x) * 3;
            rgb[n..n + 3].copy_from_slice(&c);
        }
    }
    bmp(w, h, &rgb)
}
impl Editor {
    pub fn new(v: Video, tools: &Tools, muted: bool) -> Self {
        let mut e = Self {
            surface: Default::default(),
            pos: 0.,
            begin: 0.,
            end: v.duration,
            muted,
            crop: Crop::default(),
            cropping: false,
            img: None,
            strip_image: None,
            error: None,
            wave: None,
            strip: None,
            pixels: Vec::new(),
            decoder: None,
            drag: None,
            last: Instant::now(),
            pending: false,
            v,
        };
        if e.audio() {
            e.wave = Some(Waveform::load(tools.clone(), e.v.clone()));
        } else {
            e.pixels = vec![32; THUMB_SIZE[0] * THUMB_SIZE[1] * THUMB_COUNT * 3];
            e.strip = Some(Strip::load(tools.clone(), e.v.clone()));
            e.decode(tools, false);
        }
        e
    }
    pub fn audio(&self) -> bool {
        self.v.sound.is_some()
    }
    pub fn playing(&self) -> bool {
        self.decoder.as_ref().is_some_and(|d| d.playing)
    }
    pub fn busy(&self) -> bool {
        self.surface.pending()
            || self.decoder.is_some()
            || self.pending
            || self.strip.is_some()
            || self.wave.as_ref().is_some_and(|w| w.loading)
    }
    pub fn pause(&mut self) {
        self.decoder = None;
        self.pending = false;
    }
    fn decode(&mut self, tools: &Tools, play: bool) {
        self.pause();
        self.error = None;
        self.last = Instant::now();
        if !play && self.audio() {
            return;
        }
        let start = if !play && self.pos == self.end {
            (self.end - self.v.step()).max(self.begin)
        } else {
            self.pos
        };
        match Preview::launch(tools, &self.v, start, self.end, play, !self.muted) {
            Ok(d) => self.decoder = Some(d),
            Err(err) => self.error = Some(err.to_string()),
        }
    }
    pub fn play(&mut self, tools: &Tools) {
        if self.playing() {
            self.pause();
            return;
        }
        if self.pos < self.begin || self.pos >= self.end - 0.001 {
            self.pos = self.begin;
        }
        self.decode(tools, true)
    }
    pub fn mute(&mut self, tools: &Tools) {
        self.muted = !self.muted;
        if self.playing() {
            self.decode(tools, true);
        }
    }
    pub fn seek(&mut self, pos: f64) {
        if self.playing() {
            self.pause()
        }
        self.pos = pos.clamp(0., self.v.duration);
        self.pending = !self.audio();
    }
    pub fn mark(&mut self, start: bool, t: f64) {
        if start {
            self.begin = t.clamp(0., (self.end - self.v.step()).max(0.));
            self.seek(self.begin)
        } else {
            self.end = t.clamp(
                (self.begin + self.v.step()).min(self.v.duration),
                self.v.duration,
            );
            self.seek(self.end)
        }
    }
    pub fn reset(&mut self) {
        self.crop = Crop::default();
        self.cropping = false;
        self.begin = 0.;
        self.end = self.v.duration;
        self.seek(0.);
    }
    pub fn poll(&mut self, tools: &Tools) {
        self.surface.bind();
        if let Some(w) = &mut self.wave
            && w.loading
        {
            let previous = w.peaks.last().copied();
            w.poll();
            if !w.peaks.is_empty()
                && (previous.is_none() || !w.loading || self.last.elapsed().as_millis() > 200)
            {
                self.img = Some(graph(&w.peaks, false));
                self.strip_image = Some(graph(&w.peaks, true));
                self.last = Instant::now();
            }
            if w.failed {
                self.error = Some("Не удалось загрузить звуковую волну.".into());
            }
        }
        if let Some(s) = &self.strip {
            let [tw, th] = THUMB_SIZE;
            let mut changed = false;
            loop {
                match s.rx.try_recv() {
                    Ok((i, p)) => {
                        changed = true;
                        for (y, row) in p.chunks_exact(3 * tw).enumerate() {
                            let at = (y * THUMB_COUNT + i) * tw * 3;
                            self.pixels[at..at + row.len()].copy_from_slice(row);
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.strip = None;
                        break;
                    }
                    Err(_) => break,
                }
            }
            if changed {
                self.strip_image = Some(bmp(tw * THUMB_COUNT, th, &self.pixels));
            }
        }
        if self.pending
            && (self.drag.is_none()
                || (self.decoder.is_none() && self.last.elapsed() > Duration::from_millis(80)))
        {
            self.decode(tools, false);
        }
        let Some(d) = &mut self.decoder else { return };
        let mut stop = false;
        match d.receive() {
            Ok(Some(frame)) => {
                if let Err(err) = self.surface.present(d.size, &frame) {
                    self.error = Some(format!("Ошибка вывода видео. {err:?}"));
                    self.decoder = None;
                    return;
                }
                stop = !d.playing;
            }
            Ok(None) => {}
            Err(()) => {
                self.error = Some(
                    if self.v.sound.is_some() {
                        "Ошибка воспроизведения. Проверьте устройство вывода."
                    } else {
                        "Не удалось показать кадр. Выберите другую позицию."
                    }
                    .into(),
                );
                stop = true;
            }
        }
        if d.playing && d.start.is_some() {
            self.pos = d.time().min(self.end);
            stop |= self.pos >= self.end;
        }
        if stop {
            self.decoder = None
        }
    }
    pub fn stage_size(&self, size: WindowSize) -> (f64, f64) {
        let h = (size.height - FOOT - HEADER).max(80.);
        if self.audio() {
            return ((size.width - 2. * MARGIN).max(40.), h * 0.66);
        }
        let margin = if self.cropping { 32. } else { 0. };
        let a = self.v.aspect as f64;
        let height = (h - margin).min((size.width - margin) / a).max(2.);
        (height * a, height)
    }
    pub fn pointer(
        &mut self,
        tools: &Tools,
        size: WindowSize,
        zone: Zone,
        phase: u8,
        x: f64,
        y: f64,
    ) {
        let (w, h) = self.stage_size(size);
        let width = (size.width - 2. * MARGIN).max(1.);
        let duration = self.v.duration;
        let tx = x - 16.;
        if phase == 0 {
            self.drag = None;
            match zone {
                Zone::Timeline => {
                    let (a, b) = (width * self.begin / duration, width * self.end / duration);
                    self.drag = Some(
                        if (a - 18.0..=a + 4.0).contains(&tx) && tx <= (a + b) * 0.5 {
                            Drag::Start(a - tx)
                        } else if (b - 4.0..=b + 18.0).contains(&tx) {
                            Drag::End(b - tx)
                        } else {
                            Drag::Seek
                        },
                    );
                }
                Zone::Stage if self.audio() => self.drag = Some(Drag::Seek),
                Zone::Stage if self.cropping => {
                    let [l, t, r, b] = self.crop.0.map(f64::from);
                    let side = |point: f64, min: f64, max: f64| {
                        if point <= min + 14. {
                            -1
                        } else if point >= max - 14. {
                            1
                        } else {
                            0
                        }
                    };
                    let (sx, sy) = (side(x, l * w, r * w), side(y, t * h, b * h));
                    self.drag = Some(Drag::Frame {
                        point: (x, y),
                        crop: self.crop,
                        x: sx,
                        y: sy,
                    });
                }
                Zone::Stage => {
                    self.play(tools);
                    return;
                }
            }
        }
        if let Some(d) = self.drag {
            match d {
                Drag::Seek => self.seek(if zone == Zone::Stage {
                    x / w * duration
                } else {
                    tx / width * duration
                }),
                Drag::Start(offset) => self.mark(true, (tx + offset) / width * duration),
                Drag::End(offset) => self.mark(false, (tx + offset) / width * duration),
                Drag::Frame {
                    point,
                    crop,
                    x: sx,
                    y: sy,
                } => {
                    let [l, t, r, b] = crop.0;
                    let adjust = |low: f32, high: f32, delta: f32, side: i8, n: f64| {
                        let min = (30. / n).min(1.) as f32;
                        match side {
                            -1 => ((low + delta).clamp(0., (high - min).max(0.)), high),
                            1 => (low, (high + delta).clamp((low + min).min(1.), 1.)),
                            _ => {
                                let off = delta.clamp(-low, (1. - high).max(-low));
                                (low + off, high + off)
                            }
                        }
                    };
                    let (a, right) = adjust(l, r, ((x - point.0) / w) as f32, sx, w);
                    let (c, d) = adjust(t, b, ((y - point.1) / h) as f32, sy, h);
                    self.crop = Crop([a, c, right, d]);
                }
            }
        }
        if phase == 2 {
            self.drag = None;
        }
    }
}
