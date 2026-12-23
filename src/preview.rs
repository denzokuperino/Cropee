use crate::media::{Tools, Video};
use std::{
    io::{self, Read},
    process::{Child, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Media::Audio::*;

pub const THUMB_SIZE: [usize; 2] = [144, 84];
pub const THUMB_COUNT: usize = 16;
pub struct Strip {
    pub rx: Receiver<(usize, Vec<u8>)>,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Strip {
    fn drop(&mut self) {
        self.cancelled.store(true, Release)
    }
}
impl Strip {
    pub fn load(tools: Tools, video: Video) -> Self {
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        thread::spawn(move || {
            // For small clips, use one decoder and a single pipe for the entire strip.
            if video.duration * video.fps * video.w as f64 * (video.h as f64) < 1_600_000_000. {
                let mut cmd = tools.ff();
                video.input(&mut cmd, 0.);
                let filter = format!(
                    "fps={:.8},scale=144:84:force_original_aspect_ratio=increase:flags=fast_bilinear,crop=144:84",
                    THUMB_COUNT as f64 / video.duration
                );
                if let Ok(mut child) = cmd
                    .args([
                        "-map",
                        &video.map(),
                        "-an",
                        "-frames:v",
                        &THUMB_COUNT.to_string(),
                        "-filter_threads",
                        "1",
                        "-vf",
                        &filter,
                        "-threads",
                        "1",
                        "-pix_fmt",
                        "rgb24",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ])
                    .stdout(Stdio::piped())
                    .spawn()
                {
                    let mut output = child.stdout.take().unwrap();
                    let mut done = 0;
                    for i in 0..THUMB_COUNT {
                        let mut rgb = vec![0; THUMB_SIZE[0] * THUMB_SIZE[1] * 3];
                        if stop.load(Acquire)
                            || output.read_exact(&mut rgb).is_err()
                            || tx.send((i, rgb)).is_err()
                        {
                            break;
                        }
                        done += 1;
                    }
                    if done != THUMB_COUNT {
                        let _ = child.kill();
                    }
                    let _ = child.wait();
                    if done == THUMB_COUNT {
                        return;
                    }
                }
            }
            // Seek to individual keyframes instead of decoding an entire long movie.
            for i in 0..THUMB_COUNT {
                if stop.load(Acquire) {
                    break;
                }
                let mut cmd = tools.ff();
                let time = (video.duration * (i as f64 + 0.45) / THUMB_COUNT as f64)
                    .min(video.duration - video.step());
                if video.duration > 180. {
                    cmd.arg("-noaccurate_seek");
                }
                video.input(&mut cmd, time);
                let result=cmd.args(["-map",&video.map(),"-an","-frames:v","1","-filter_threads","1",
                    "-vf","scale=144:84:force_original_aspect_ratio=increase:flags=fast_bilinear,crop=144:84",
                    "-threads","1","-pix_fmt","rgb24","-f","rawvideo","pipe:1"]).output();
                if let Ok(r) = result {
                    if r.stdout.len() == THUMB_SIZE[0] * THUMB_SIZE[1] * 3 {
                        if tx.send((i, r.stdout)).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Self { rx, cancelled }
    }
}

pub struct Preview {
    pub origin: f64,
    pub fps: f64,
    pub size: [usize; 2],
    pub playing: bool,
    pub start: Option<Instant>,
    pub shown: usize,
    frames: Receiver<Vec<u8>>,
    children: Vec<Child>,
    ready: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.cancelled.store(true, Release);
        for c in &mut self.children {
            let _ = c.kill();
        }
        for mut child in std::mem::take(&mut self.children) {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
impl Preview {
    pub fn launch(
        tools: &Tools,
        v: &Video,
        pos: f64,
        end: f64,
        play: bool,
        sound: bool,
    ) -> io::Result<Self> {
        let origin = pos.clamp(0., v.duration - v.step());
        if v.sound.is_some() {
            let (tx, frames) = mpsc::sync_channel(1);
            let ready = Arc::new(AtomicBool::new(false));
            let cancelled = Arc::new(AtomicBool::new(false));
            let mut children = Vec::new();
            if sound {
                let mut cmd = tools.ff();
                v.input(&mut cmd, origin);
                let mut audio = cmd
                    .args([
                        "-t",
                        &format!("{:.6}", (end - origin).max(v.step())),
                        "-vn",
                        "-map",
                        "0:a:0",
                        "-ac",
                        "2",
                        "-ar",
                        "48000",
                        "-f",
                        "s16le",
                        "pipe:1",
                    ])
                    .stdout(Stdio::piped())
                    .spawn()?;
                let pipe = audio.stdout.take().unwrap();
                let (go, stop) = (ready.clone(), cancelled.clone());
                thread::spawn(move || {
                    play_audio(pipe, go, stop, Some(tx));
                });
                children.push(audio);
            } else {
                let _ = tx.send(Vec::new());
            }
            return Ok(Self {
                origin,
                fps: 1.,
                size: [0, 0],
                playing: true,
                start: None,
                shown: 0,
                frames,
                children,
                ready,
                cancelled,
            });
        }
        let size = v.preview_size();
        let fps = v.fps.min(30.);
        let filter = format!("scale={}:{}:flags=fast_bilinear", size[0], size[1]);
        let filter = if play {
            format!("fps={fps:.6}:round=up,{filter}")
        } else {
            filter
        };
        let mut cmd = tools.ff();
        v.input(&mut cmd, origin);
        if play {
            cmd.args(["-t", &format!("{:.6}", (end - origin).max(v.step()))]);
        } else {
            cmd.args(["-frames:v", "1"]);
        }
        let mut video = cmd
            .args([
                "-map",
                &v.map(),
                "-an",
                "-filter_threads",
                "2",
                "-vf",
                &filter,
                "-threads",
                "1",
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .spawn()?;
        let mut output = video.stdout.take().unwrap();
        let (tx, frames) = mpsc::sync_channel(3);
        let ready = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut children = vec![video];
        if play && sound && v.audio > 0 {
            let mut cmd = tools.ff();
            v.input(&mut cmd, origin);
            if let Ok(mut audio) = cmd
                .args([
                    "-t",
                    &format!("{:.6}", (end - origin).max(v.step())),
                    "-vn",
                    "-map",
                    "0:a:0",
                    "-af",
                    "aresample=async=1:first_pts=0",
                    "-ac",
                    "2",
                    "-ar",
                    "48000",
                    "-f",
                    "s16le",
                    "pipe:1",
                ])
                .stdout(Stdio::piped())
                .spawn()
            {
                let pipe = audio.stdout.take().unwrap();
                let (go, stop) = (ready.clone(), cancelled.clone());
                thread::spawn(move || play_audio(pipe, go, stop, None));
                children.push(audio);
            }
        }
        thread::spawn(move || {
            loop {
                let mut frame = vec![0u8; size[0] * size[1] * 4];
                if output.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
                    break;
                }
                if !play {
                    break;
                }
            }
            drop(tx);
        });
        Ok(Self {
            origin,
            fps,
            size,
            playing: play,
            start: None,
            shown: 0,
            frames,
            children,
            ready,
            cancelled,
        })
    }
    pub fn time(&self) -> f64 {
        self.origin + self.start.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.)
    }
    pub fn receive(&mut self) -> Result<Option<Vec<u8>>, ()> {
        let due = if self.playing {
            ((self.time() - self.origin) * self.fps) as usize + 1
        } else {
            1
        };
        let mut latest = None;
        while self.shown < due {
            match self.frames.try_recv() {
                Ok(pixels) => {
                    if self.shown == 0 {
                        self.start = Some(Instant::now());
                        self.ready.store(true, Release);
                    }
                    self.shown += 1;
                    if !pixels.is_empty() {
                        latest = Some(pixels);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) if self.shown == 0 => return Err(()),
                Err(_) => break,
            }
        }
        Ok(latest)
    }
}

// Each PCM buffer and header stays at a fixed address until WinMM releases it.
struct Block {
    header: Box<WAVEHDR>,
    pcm: Box<[u8]>,
    queued: bool,
}
impl Block {
    const LEN: u32 = std::mem::size_of::<WAVEHDR>() as u32;
    fn new() -> Self {
        Self {
            header: Box::default(),
            pcm: vec![0; 3840].into_boxed_slice(),
            queued: false,
        }
    }
    fn release(&mut self, out: HWAVEOUT) -> bool {
        if self.queued {
            if unsafe { waveOutUnprepareHeader(out, &mut *self.header, Self::LEN) } != 0 {
                return false;
            }
            self.queued = false;
        }
        true
    }
}
struct Wave {
    out: HWAVEOUT,
    blocks: [Block; 4],
}
impl Drop for Wave {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.out);
        }
        for b in &mut self.blocks {
            b.release(self.out);
        }
        unsafe {
            waveOutClose(self.out);
        }
    }
}
fn play_audio(
    mut pipe: impl Read,
    ready: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    mut signal: Option<mpsc::SyncSender<Vec<u8>>>,
) {
    let fmt = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: 48000,
        nAvgBytesPerSec: 192000,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut out = std::ptr::null_mut();
    if unsafe { waveOutOpen(&mut out, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) } != 0 {
        return;
    }
    let mut wave = Wave {
        out,
        blocks: std::array::from_fn(|_| Block::new()),
    };
    let mut idx = 0;
    loop {
        if stop.load(Acquire) {
            return;
        }
        let block = &mut wave.blocks[idx];
        if !block.release(out) {
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        let mut n = 0;
        while n < block.pcm.len() {
            match pipe.read(&mut block.pcm[n..]) {
                Ok(0) | Err(_) => break,
                Ok(len) => n += len,
            }
        }
        if n < 4 {
            break;
        }
        if let Some(tx) = signal.take() {
            let _ = tx.send(Vec::new());
        }
        while !ready.load(Acquire) {
            if stop.load(Acquire) {
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
        *block.header = WAVEHDR {
            lpData: block.pcm.as_mut_ptr(),
            dwBufferLength: (n & !3) as u32,
            ..Default::default()
        };
        if unsafe { waveOutPrepareHeader(out, &mut *block.header, Block::LEN) } != 0 {
            return;
        }
        block.queued = true;
        if unsafe { waveOutWrite(out, &mut *block.header, Block::LEN) } != 0 {
            return;
        }
        idx = (idx + 1) % 4;
    }
    while !stop.load(Acquire) && wave.blocks.iter_mut().any(|b| !b.release(out)) {
        thread::sleep(Duration::from_millis(3));
    }
}
