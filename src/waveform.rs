use crate::media::{Tools, Video};
use std::{
    io::Read,
    process::Stdio,
    sync::mpsc::{self, Receiver},
    thread,
    time::Instant,
};
const BINS: usize = 2400;
const HZ: f64 = 16000.;

pub struct Waveform {
    rx: Receiver<Vec<f32>>,
    pub peaks: Vec<f32>,
    pub loading: bool,
    pub failed: bool,
}
impl Waveform {
    pub fn load(tools: Tools, clip: Video) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut cmd = tools.ff();
            clip.input(&mut cmd, 0.);
            if let Ok(mut child) = cmd
                .args([
                    "-map", "0:a:0", "-vn", "-ac", "2", "-ar", "16000", "-f", "s16le", "pipe:1",
                ])
                .stdout(Stdio::piped())
                .spawn()
            {
                let mut pipe = child.stdout.take().unwrap();
                let mut peaks = vec![0f32; BINS];
                let mut pcm = vec![0u8; 65536];
                let mut count = 0usize;
                let mut tail = 0;
                let mut tick = Instant::now();
                let factor = BINS as f64 / (clip.duration * HZ);
                loop {
                    let Ok(n) = pipe.read(&mut pcm[tail..]) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    let total = tail + n;
                    for s in pcm[..total].chunks_exact(4) {
                        let l = i16::from_le_bytes([s[0], s[1]]).unsigned_abs();
                        let r = i16::from_le_bytes([s[2], s[3]]).unsigned_abs();
                        let index = ((count as f64 * factor) as usize).min(BINS - 1);
                        peaks[index] = peaks[index].max(l.max(r) as f32 / 32768.);
                        count += 1;
                    }
                    tail = total % 4;
                    pcm.copy_within(total - tail..total, 0);
                    if tick.elapsed().as_millis() > 120 {
                        if matches!(
                            tx.try_send(peaks.clone()),
                            Err(mpsc::TrySendError::Disconnected(_))
                        ) {
                            let _ = child.kill();
                            let _ = child.wait();
                            return;
                        }
                        tick = Instant::now();
                    }
                }
                let _ = child.wait();
                if count > 0 {
                    let _ = tx.send(peaks);
                }
            }
            drop(tx);
        });
        Self {
            rx,
            peaks: Vec::new(),
            loading: true,
            failed: false,
        }
    }
    pub fn poll(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(mut p) => {
                    let max = p.iter().copied().fold(0.01f32, f32::max);
                    for x in &mut p {
                        *x = (*x / max).powf(0.68)
                    }
                    self.peaks = p;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = false;
                    self.failed = self.peaks.is_empty();
                    break;
                }
            }
        }
    }
}
