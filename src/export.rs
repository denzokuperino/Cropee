use crate::media::{Crop, Stamp, Tools, Video, extension};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::*},
        mpsc,
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

pub const OUTPUTS: &[&str] = &[
    "mp4", "mov", "mkv", "m4v", "webm", "avi", "ts", "m2ts", "mts", "wmv", "asf", "flv", "mpeg",
    "mpg", "ogv", "3gp", "gif", "wav", "mp3",
];
pub const CANCELLED: &str = "Сохранение отменено";
#[derive(Clone)]
pub struct Plan {
    pub tools: Tools,
    pub video: Video,
    pub dest: PathBuf,
    pub original: Option<Stamp>,
    pub start: f64,
    pub end: f64,
    pub crop: Crop,
}
pub struct Job {
    pub rx: mpsc::Receiver<Result<PathBuf, String>>,
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    pub replace: bool,
}
impl Job {
    pub fn spawn(plan: Plan) -> Self {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let replace = plan.dest == plan.video.path;
        let (p, c) = (progress.clone(), cancel.clone());
        thread::spawn(move || {
            let _ = tx.send(plan.run(&p, &c).map(|_| plan.dest));
        });
        Self {
            rx,
            progress,
            cancel,
            replace,
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Release);
    }
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
impl Temporary {
    fn create(dest: &Path) -> Result<Self, String> {
        for n in 0..1000 {
            let path = dest.with_file_name(format!(
                ".cropee-{}-{n}.{}",
                std::process::id(),
                extension(dest)
            ));
            if path == dest {
                continue;
            }
            match fs::File::create_new(&path) {
                Ok(_) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Не удалось создать файл в этой папке. {e}")),
            }
        }
        Err("Нет свободного имени для временного файла.".into())
    }
}
fn commit(src: &Path, dest: &Path, exists: bool) -> Result<(), String> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if exists {
        flags |= MOVEFILE_REPLACE_EXISTING
    }
    if unsafe { MoveFileExW(wide(src).as_ptr(), wide(dest).as_ptr(), flags) } == 0 {
        return Err(format!(
            "Не удалось сохранить файл. Возможно, он открыт в другой программе.\n{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}
impl Plan {
    pub fn run(&self, progress: &AtomicU32, cancel: &AtomicBool) -> Result<(), String> {
        let v = &self.video;
        let len = self.end - self.start;
        let ext = extension(&self.dest);
        if !(self.start >= 0. && len > 0. && self.end <= v.duration + 0.001) {
            return Err("Проверьте границы фрагмента.".into());
        }
        if v.sound.is_some() != matches!(ext.as_str(), "mp3" | "wav") {
            return Err("Выберите подходящий тип файла.".into());
        }
        if !OUTPUTS.contains(&ext.as_str()) {
            return Err(
                "Этот формат доступен только для чтения. Сохраните копию в MP4 или MKV.".into(),
            );
        }
        if self.dest == v.path && self.original.as_ref() != Some(&v.stamp) {
            return Err("Исходный файл изменился. Откройте его заново.".into());
        }
        if Stamp::read(&v.path).ok().as_ref() != Some(&v.stamp) {
            return Err("Исходный файл изменился. Откройте его заново.".into());
        }
        if cancel.load(Acquire) {
            return Err(CANCELLED.into());
        }
        let tmp = Temporary::create(&self.dest)?;
        let mut cmd = self.tools.ff();
        cmd.args(["-y", "-progress", "pipe:1"]);
        v.input(&mut cmd, self.start);
        cmd.args([
            "-t",
            &format!("{len:.6}"),
            "-map",
            &v.map(),
            "-map_chapters",
            "-1",
            "-sn",
            "-dn",
        ]);
        let [x, y, w, h] = self.crop.pixels(v.w, v.h);
        if let Some(spec) = &v.sound {
            if ext == "mp3" {
                cmd.args(["-c:a", "libmp3lame", "-q:a", "1"]);
                if spec.channels > 2 {
                    cmd.args(["-ac", "2"]);
                }
                if extension(&v.path) == "mp3" && v.extra {
                    cmd.args([
                        "-map",
                        "0:v?",
                        "-c:v",
                        "copy",
                        "-disposition:v",
                        "attached_pic",
                    ]);
                }
            } else {
                let codec = match spec.codec.as_str() {
                    "pcm_u8" | "pcm_s16le" | "pcm_s24le" | "pcm_s32le" | "pcm_f32le"
                    | "pcm_f64le" => spec.codec.as_str(),
                    _ => "pcm_s16le",
                };
                cmd.args(["-vn", "-c:a", codec, "-rf64", "auto"]);
            }
        } else {
            if ext != "gif" {
                cmd.args(["-map", "0:a?"]);
            } else {
                cmd.arg("-an");
            }
            let mut filters = Vec::new();
            if self.crop != Crop::default() {
                filters.push(format!("crop={w}:{h}:{x}:{y}:exact=1"));
            }
            filters.push("pad=ceil(iw/2)*2:ceil(ih/2)*2".to_owned());
            let opts: &[&str] = match ext.as_str() {
                "webm" => &[
                    "-c:v",
                    "libvpx-vp9",
                    "-crf",
                    "26",
                    "-b:v",
                    "0",
                    "-deadline",
                    "good",
                    "-cpu-used",
                    "5",
                    "-row-mt",
                    "1",
                    "-c:a",
                    "libopus",
                    "-b:a",
                    "160k",
                ],
                "avi" => &[
                    "-c:v",
                    "mpeg4",
                    "-q:v",
                    "2",
                    "-c:a",
                    "libmp3lame",
                    "-b:a",
                    "192k",
                    "-ac",
                    "2",
                ],
                "asf" | "wmv" => &[
                    "-c:v", "wmv2", "-q:v", "2", "-c:a", "wmav2", "-ac", "2", "-b:a", "192k",
                ],
                "ogv" => &[
                    "-c:v",
                    "libtheora",
                    "-q:v",
                    "8",
                    "-c:a",
                    "libvorbis",
                    "-q:a",
                    "5",
                ],
                "mpg" | "mpeg" => &[
                    "-c:v",
                    "mpeg2video",
                    "-q:v",
                    "2",
                    "-r",
                    "30",
                    "-c:a",
                    "mp2",
                    "-b:a",
                    "224k",
                    "-ac",
                    "2",
                    "-ar",
                    "48000",
                ],
                "gif" => &["-c:v", "gif", "-loop", "0"],
                _ => &[
                    "-c:v", "libx264", "-preset", "veryfast", "-crf", "17", "-c:a", "aac", "-b:a",
                    "192k",
                ],
            };
            cmd.args(["-vf", &filters.join(",")]).args(opts);
            if ext != "gif" {
                cmd.args(["-pix_fmt", "yuv420p"]);
            }
            match ext.as_str() {
                "mp4" | "m4v" | "mov" | "3gp" => {
                    cmd.args(["-movflags", "+faststart"]);
                }
                "ts" | "mts" | "m2ts" => {
                    cmd.args(["-f", "mpegts"]);
                }
                _ => {}
            }
        }
        let mut child = cmd
            .arg(&tmp.0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Ошибка запуска FFmpeg. {e}"))?;
        let stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let err = thread::spawn(move || {
            let mut data = Vec::new();
            let _ = Read::by_ref(&mut stderr).take(8192).read_to_end(&mut data);
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
            String::from_utf8_lossy(&data)
                .lines()
                .take(3)
                .collect::<Vec<_>>()
                .join("\n")
        });
        let status = thread::scope(|s| -> Result<_, String> {
            s.spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(us) = line
                        .strip_prefix("out_time_us=")
                        .and_then(|x| x.parse::<f64>().ok())
                    {
                        progress.store((us / 10000. / len).clamp(0., 99.) as u32, Release);
                    }
                }
            });
            loop {
                if cancel.load(Acquire) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CANCELLED.into());
                }
                match child.try_wait() {
                    Ok(Some(status)) => return Ok(status),
                    Ok(None) => thread::sleep(Duration::from_millis(45)),
                    Err(e) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(e.to_string());
                    }
                }
            }
        })?;
        let error = err.join().unwrap_or_default();
        if !status.success() {
            return Err(format!(
                "Не удалось записать файл. Проверьте свободное место или выберите другой формат.\n{error}"
            ));
        }
        let out = self
            .tools
            .probe(&tmp.0)
            .map_err(|_| "Проверка сохранённого файла не пройдена. Оригинал сохранён.")?;
        let tolerance = if v.sound.is_some() {
            if ext == "wav" { 0.10 } else { 0.20 }
        } else {
            (3. / v.fps).max(0.25).max(len * 0.005)
        };
        if let Some(spec) = &v.sound
            && ext == "wav"
            && out
                .sound
                .as_ref()
                .is_none_or(|s| s.rate != spec.rate || s.channels != spec.channels)
        {
            return Err(
                "При сохранении WAV изменилась частота или число каналов. Файл не заменён.".into(),
            );
        }
        if (out.duration - len).abs() > tolerance
            || (ext != "gif" && out.audio != v.audio)
            || out.w != w.next_multiple_of(2)
            || out.h != h.next_multiple_of(2)
        {
            return Err("Длина, размер или число дорожек не совпали после экспорта. Файл не заменён. Попробуйте другой формат.".into());
        }
        if cancel.load(Acquire) {
            return Err(CANCELLED.into());
        }
        if Stamp::read(&self.dest).ok() != self.original
            || Stamp::read(&v.path).ok().as_ref() != Some(&v.stamp)
        {
            return Err("Файл изменился во время экспорта. Замена отменена.".into());
        }
        commit(&tmp.0, &self.dest, self.original.is_some())?;
        progress.store(100, Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    #[test]
    #[ignore = "Needs CROPEE_TEST_DIR with a generated input clip"]
    fn integration() {
        let dir = PathBuf::from(env::var_os("CROPEE_TEST_DIR").unwrap());
        let tools = Tools::locate().unwrap();
        let path = dir.join("Видео • тест 01.mp4");
        let video = tools.probe(&path).unwrap();
        let progress = AtomicU32::new(0);
        let cancel = AtomicBool::new(false);
        let mut plan = Plan {
            tools: tools.clone(),
            video: video.clone(),
            dest: dir.join("result test.mp4"),
            original: None,
            start: 1.2,
            end: 5.4,
            crop: Crop([0.1, 0.05, 0.9, 0.95]),
        };
        for ext in ["mp4", "mkv", "webm", "mov", "avi", "ts", "wmv", "gif"] {
            plan.dest.set_extension(ext);
            plan.original = Stamp::read(&plan.dest).ok();
            plan.run(&progress, &cancel)
                .unwrap_or_else(|e| panic!("{ext}: {e}"));
            let out = tools.probe(&plan.dest).unwrap();
            assert!((out.duration - 4.2).abs() < 0.25);
            assert_eq!(out.h, 432);
        }
        let target = dir.join("replace test.mp4");
        fs::copy(&path, &target).unwrap();
        plan.video = tools.probe(&target).unwrap();
        plan.dest = target.clone();
        plan.original = Some(plan.video.stamp.clone());
        plan.crop = Crop::default();
        let before = fs::read(&target).unwrap();
        cancel.store(true, Release);
        assert_eq!(plan.run(&progress, &cancel), Err(CANCELLED.into()));
        assert_eq!(fs::read(&target).unwrap(), before);
        cancel.store(false, Release);
        plan.run(&progress, &cancel).unwrap();
        assert!((tools.probe(&target).unwrap().duration - 4.2).abs() < 0.05);
        assert!(plan.run(&progress, &cancel).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        plan.video = tools.probe(&dir.join("portrait.mov")).unwrap();
        assert_eq!(
            (plan.video.w, plan.video.h, plan.video.audio),
            (480, 854, 0)
        );
        plan.dest = dir.join("rotated.mp4");
        plan.original = Stamp::read(&plan.dest).ok();
        plan.crop = Crop([0.1, 0.1, 0.9, 0.9]);
        plan.run(&progress, &cancel).unwrap();
        let out = tools.probe(&plan.dest).unwrap();
        assert_eq!((out.w, out.h, out.audio), (384, 684, 0));
        plan.video = tools.probe(&dir.join("silent.mov")).unwrap();
        plan.dest = dir.join("no-audio.mkv");
        plan.original = Stamp::read(&plan.dest).ok();
        plan.crop = Crop::default();
        plan.run(&progress, &cancel).unwrap();
        let out = tools.probe(&plan.dest).unwrap();
        assert_eq!((out.w, out.h, out.audio), (854, 480, 0));
        let mut abort = plan.clone();
        abort.dest = dir.join("cancelled.webm");
        abort.video = tools.probe(&path).unwrap();
        abort.original = None;
        let job = Job::spawn(abort.clone());
        std::thread::sleep(Duration::from_millis(130));
        job.cancel.store(true, Release);
        assert_eq!(
            job.rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            Err(CANCELLED.into())
        );
        assert!(!abort.dest.exists());
    }
}
