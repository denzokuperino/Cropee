use serde_json::Value;
use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::SystemTime,
};

pub const EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "m4v", "wmv", "mpg", "mpeg", "ts", "m2ts", "mts", "flv",
    "3gp", "3g2", "vob", "ogv", "asf", "mxf", "m2v", "mpv", "mpe", "f4v", "divx", "rm", "rmvb",
    "qt", "dv", "hevc", "h264", "h265", "av1", "y4m", "gif", "m2t", "mod", "tod", "mjpg", "mjpeg",
    "nut", "ogm", "amv", "m1v", "avchd", "dvr-ms", "wtv", "bik", "smk", "mp3", "wav",
];

#[derive(Clone, Debug)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Tools {
    pub fn locate() -> Result<Self, String> {
        let mut dirs = Vec::new();
        if let Ok(exe) = env::current_exe() {
            if let Some(p) = exe.parent() {
                dirs.push(p.to_owned());
                dirs.push(p.join("bin"));
            }
        }
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join(r"Microsoft\WinGet\Links"));
        }
        if let Some(path) = env::var_os("PATH") {
            dirs.extend(env::split_paths(&path).filter(|p| p.is_absolute()));
        }
        for dir in dirs {
            let ffmpeg = dir.join("ffmpeg.exe");
            let ffprobe = dir.join("ffprobe.exe");
            if ffmpeg.is_file() && ffprobe.is_file() {
                return Ok(Self { ffmpeg, ffprobe });
            }
        }
        Err("Не найдены ffmpeg.exe и ffprobe.exe. Установите FFmpeg или положите оба файла рядом с Cropee.exe.".into())
    }
    pub fn ff(&self) -> Command {
        let mut cmd = hidden(&self.ffmpeg);
        cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-nostats"]);
        cmd
    }
    pub fn probe(&self, path: &Path) -> Result<Video, String> {
        let stamp = Stamp::read(path).map_err(|e| format!("Невозможно открыть файл. {e}"))?;
        let result=hidden(&self.ffprobe)
            .args(["-v","error","-protocol_whitelist","file,pipe","-show_entries",
                "stream=index,codec_type,width,height,codec_name,sample_rate,channels,sample_aspect_ratio,avg_frame_rate,r_frame_rate,duration,color_transfer:stream_side_data=rotation:stream_disposition=attached_pic:format=duration",
                "-of","json","-i"]).arg(path)
            .output().map_err(|e|format!("Не удалось запустить ffprobe. {e}"))?;
        if !result.status.success() {
            return Err("Не удалось прочитать файл. Проверьте формат и целостность файла.".into());
        }
        let json: Value = serde_json::from_slice(&result.stdout)
            .map_err(|_| "Не удалось разобрать параметры файла.")?;
        let streams = json["streams"]
            .as_array()
            .ok_or("Медиаданные не найдены.")?;
        if let Some(s) = streams.iter().find(|s| s["codec_type"] == "audio")
            && matches!(extension(path).as_str(), "mp3" | "wav")
        {
            let duration = number(&s["duration"])
                .or_else(|| number(&json["format"]["duration"]))
                .ok_or("Не удалось определить длительность записи.")?;
            let spec = AudioSpec {
                rate: number(&s["sample_rate"]).unwrap_or(44100.) as u32,
                channels: s["channels"].as_u64().unwrap_or(1) as u32,
                codec: s["codec_name"].as_str().unwrap_or_default().to_string(),
            };
            return Ok(Video {
                path: path.to_owned(),
                duration,
                w: 0,
                h: 0,
                aspect: 1.,
                fps: 100.,
                track: s["index"].as_u64().unwrap_or(0),
                audio: 1,
                extra: streams.len() > 1,
                stamp,
                hdr: false,
                sound: Some(spec),
            });
        }
        let stream = streams
            .iter()
            .find(|s| {
                s["codec_type"] == "video"
                    && s["disposition"]["attached_pic"] != 1
                    && s["width"].as_u64().unwrap_or(0) > 0
            })
            .ok_or("В файле нет видеодорожки.")?;
        let audio = streams
            .iter()
            .filter(|s| s["codec_type"] == "audio")
            .count();
        let extra = streams.len() > 1 + audio;
        let duration = number(&stream["duration"])
            .or_else(|| number(&json["format"]["duration"]))
            .ok_or("Не удалось определить длину видео. Откройте файл с указанием длительности.")?;
        let mut w = stream["width"].as_u64().unwrap_or(0) as u32;
        let mut h = stream["height"].as_u64().unwrap_or(0) as u32;
        if w < 2 || h < 2 || w > 65535 || h > 65535 {
            return Err("Недопустимый размер кадра.".into());
        }
        let mut sar = ratio(&stream["sample_aspect_ratio"], ':').unwrap_or(1.);
        if let Some(data) = stream["side_data_list"].as_array() {
            if data
                .iter()
                .any(|d| d["rotation"].as_i64().unwrap_or(0).rem_euclid(180) == 90)
            {
                std::mem::swap(&mut w, &mut h);
                sar = 1.0 / sar;
            }
        }
        let fps = ratio(&stream["avg_frame_rate"], '/')
            .or_else(|| ratio(&stream["r_frame_rate"], '/'))
            .unwrap_or(30.)
            .clamp(1., 240.);
        Ok(Video {
            path: path.to_owned(),
            duration,
            w,
            h,
            aspect: (w as f64 * sar / h as f64).clamp(0.01, 100.) as f32,
            fps,
            track: stream["index"].as_u64().unwrap_or(0),
            audio,
            extra,
            stamp,
            sound: None,
            hdr: matches!(
                stream["color_transfer"].as_str(),
                Some("smpte2084" | "arib-std-b67")
            ),
        })
    }
}

fn hidden(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

fn number(v: &Value) -> Option<f64> {
    v.as_str()?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n > 0.0)
}
fn ratio(v: &Value, sep: char) -> Option<f64> {
    let (a, b) = v.as_str()?.split_once(sep)?;
    let n = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    (n.is_finite() && n > 0.).then_some(n)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stamp(pub u64, pub SystemTime);
impl Stamp {
    pub fn read(path: &Path) -> io::Result<Self> {
        let m = fs::metadata(path)?;
        Ok(Self(m.len(), m.modified()?))
    }
}
#[derive(Clone, Debug)]
pub struct AudioSpec {
    pub rate: u32,
    pub channels: u32,
    pub codec: String,
}
#[derive(Clone, Debug)]
pub struct Video {
    pub sound: Option<AudioSpec>,
    pub path: PathBuf,
    pub duration: f64,
    pub w: u32,
    pub h: u32,
    pub aspect: f32,
    pub fps: f64,
    pub track: u64,
    pub audio: usize,
    pub extra: bool,
    pub stamp: Stamp,
    pub hdr: bool,
}

impl Video {
    pub fn map(&self) -> String {
        format!("0:{}", self.track)
    }
    pub fn step(&self) -> f64 {
        (1. / self.fps).min(self.duration)
    }
    pub fn preview_size(&self) -> [usize; 2] {
        let factor = (self.h.min(900) as f32).min(1440. / self.aspect);
        [
            (factor * self.aspect).round().max(2.) as usize,
            factor.round().max(2.) as usize,
        ]
    }
    pub fn input(&self, cmd: &mut Command, time: f64) {
        cmd.args([
            "-protocol_whitelist",
            "file,pipe",
            "-threads",
            "4",
            "-ss",
            &format!("{:.6}", time.max(0.)),
            "-i",
        ])
        .arg(&self.path);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop(pub [f32; 4]);
impl Default for Crop {
    fn default() -> Self {
        Self([0., 0., 1., 1.])
    }
}
impl Crop {
    pub fn pixels(self, w: u32, h: u32) -> [u32; 4] {
        if w < 2 || h < 2 {
            return [0, 0, 0, 0];
        }
        let [l, t, r, b] = self.0;
        let axis = |lo: f32, hi: f32, n: u32| {
            let start = (((lo * n as f32).round() as u32).min(n - 2)) & !1;
            let end = ((hi * n as f32).round() as u32).clamp(start + 2, n);
            let len = if end == n && start == 0 {
                n
            } else {
                (end - start) & !1
            };
            (start, len)
        };
        let (x, width) = axis(l, r, w);
        let (y, height) = axis(t, b, h);
        [x, y, width, height]
    }
}
pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
pub fn clock(sec: f64, ms: bool) -> String {
    let n = (sec.max(0.) * 1000.).round() as u64;
    let (s, m, h) = (n / 1000 % 60, n / 60000 % 60, n / 3600000);
    let mut out = if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    };
    if ms {
        out.push_str(&format!(".{:03}", n % 1000));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamp_rollover() {
        assert_eq!(clock(59.9996, true), "01:00.000");
        assert_eq!(clock(3601.125, true), "01:00:01.125")
    }
    #[test]
    fn bounds() {
        assert_eq!(
            Crop([0.1, 0.1, 0.9, 0.9]).pixels(1920, 1080),
            [192, 108, 1536, 864]
        );
        for n in 2..513 {
            for c in [
                Crop::default(),
                Crop([0., 0.01, 0.88, 1.]),
                Crop([0.999; 4]),
            ] {
                let [x, y, w, h] = c.pixels(n, n);
                assert!(x + w <= n && y + h <= n && w >= 2 && h >= 2);
            }
        }
    }
}
