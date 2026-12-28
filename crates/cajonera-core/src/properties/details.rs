//! Optional format readers. Decode headers only. Helpers have a deadline,
//! bounded output, no shell and receive absolute filenames as separate args.
use std::{
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub type Fields = Vec<(&'static str, String)>;

fn add(rows: &mut Fields, key: &'static str, value: impl ToString) {
    let v: String = value
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect();
    if !v.is_empty() && v != "N/A" {
        rows.push((key, v));
    }
}

pub fn media(path: &Path, mime: &str, cancel: impl Fn() -> bool) -> io::Result<Fields> {
    let mut rows = vec![];
    if std::fs::metadata(path).is_ok_and(|m| crate::platform::is_online_only(&m)) {
        return Ok(rows);
    }
    if mime.starts_with("image/") {
        let mut bytes = Vec::new();
        super::open_entry(path, false)?
            .take(4 * 1024 * 1024)
            .read_to_end(&mut bytes)?;
        let mut cursor = io::Cursor::new(bytes);
        if let Ok((w, h)) = image::ImageReader::new(&mut cursor)
            .with_guessed_format()?
            .into_dimensions()
        {
            add(&mut rows, "dimensions", format!("{w} × {h} px"));
            add(
                &mut rows,
                "resolution",
                format!("{:.1} MP", w as f64 * h as f64 / 1e6),
            );
            let (mut a, mut b) = (w, h);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            if let Some(a) = std::num::NonZeroU32::new(a) {
                add(&mut rows, "ratio", format!("{}:{}", w / a, h / a));
            }
        }
        cursor.set_position(0);
        if let Ok(fields) = exif::Reader::new().read_from_container(&mut cursor) {
            use exif::Tag;
            for (key, tag) in [
                ("make", Tag::Make),
                ("camera", Tag::Model),
                ("lens", Tag::LensModel),
                ("aperture", Tag::FNumber),
                ("exposure", Tag::ExposureTime),
                ("iso", Tag::PhotographicSensitivity),
                ("taken", Tag::DateTimeOriginal),
                ("color", Tag::ColorSpace),
            ] {
                if let Some(f) = fields.get_field(tag, exif::In::PRIMARY) {
                    add(&mut rows, key, f.display_value().with_unit(&fields));
                }
            }
        }
    } else if mime == "application/pdf" {
        let data = probe("pdfinfo", &["-enc", "UTF-8"], path, cancel)?;
        for line in data.lines() {
            if let Some((name, v)) = line.split_once(':') {
                let key = match name {
                    "Title" => "title",
                    "Author" => "author",
                    "Pages" => "pages",
                    "Creator" => "creator",
                    "PDF version" => "version",
                    "Encrypted" => "encrypted",
                    "CreationDate" => "created",
                    _ => continue,
                };
                add(&mut rows, key, v.trim());
            }
        }
    } else if mime.starts_with("video/") || mime.starts_with("audio/") {
        let data = probe(
            "ffprobe",
            &[
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-format_whitelist",
                "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,mp3,flac,wav,aac,avi,mpeg,mpegts,asf",
                "-show_entries",
                "format=duration,bit_rate:format_tags=artist,album,title,genre,date:stream=codec_type,codec_name,width,height,avg_frame_rate,channels,sample_rate",
                "-of",
                "json",
                "-i",
            ],
            path,
            cancel,
        )?;
        let json: serde_json::Value = serde_json::from_str(&data)?;
        let format = &json["format"];
        if let Some(sec) = format["duration"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
        {
            let n = sec.round() as u64;
            add(
                &mut rows,
                "duration",
                format!("{:02}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60),
            );
        }
        if let Some(rate) = format["bit_rate"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
        {
            add(&mut rows, "bitrate", format!("{} kb/s", rate / 1000));
        }
        for key in ["title", "artist", "album", "genre", "date"] {
            if let Some(val) = format["tags"][key].as_str() {
                add(&mut rows, key, val);
            }
        }
        for stream in json["streams"].as_array().into_iter().flatten().take(8) {
            let kind = match stream["codec_type"].as_str() {
                Some("video") => "video",
                Some("audio") => "audio",
                _ => continue,
            };
            if let Some(v) = stream["codec_name"].as_str() {
                add(&mut rows, kind, v);
            }
            if let (Some(w), Some(h)) = (stream["width"].as_u64(), stream["height"].as_u64()) {
                add(&mut rows, "dimensions", format!("{w} × {h} px"));
            }
            if let Some((a, b)) = stream["avg_frame_rate"]
                .as_str()
                .and_then(|s| s.split_once('/'))
                && let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>())
                && b > 0.
            {
                add(&mut rows, "fps", format!("{:.2}", a / b));
            }
            if let Some(n) = stream["channels"].as_u64() {
                add(&mut rows, "channels", n);
            }
            if let Some(n) = stream["sample_rate"].as_str() {
                add(&mut rows, "frequency", format!("{n} Hz"));
            }
        }
    }
    Ok(rows)
}

fn probe(name: &str, args: &[&str], path: &Path, cancel: impl Fn() -> bool) -> io::Result<String> {
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let program = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| p.is_file())
        .ok_or(io::ErrorKind::NotFound)?;
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args(args)
        .arg(path)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut out = child.stdout.take().unwrap().take(128 * 1024);
    let mut data = Vec::new();
    let start = Instant::now();
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| out.read_to_end(&mut data));
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(io::ErrorKind::InvalidData.into()),
                Ok(None) if !cancel() && start.elapsed() < Duration::from_secs(5) => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
        }
        reader.join().map_err(|_| io::ErrorKind::Other)??;
        Ok::<(), io::Error>(())
    })?;
    Ok(String::from_utf8_lossy(&data).into_owned())
}

pub fn disk(path: &Path) -> Option<(String, bool)> {
    #[cfg(target_os = "linux")]
    {
        let data = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
        let mounts = crate::mounts::mountinfo::parse(&data);
        let mount = mounts
            .iter()
            .filter(|m| path.starts_with(&m.mount_point))
            .max_by_key(|m| m.mount_point.as_os_str().len())?;
        Some((
            mount.fs_type.clone(),
            mount.options.split(',').any(|o| o == "ro"),
        ))
    }
    #[cfg(windows)]
    {
        cajonera_winshare::volumes::local_volume_details(path)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Set CAJONERA_TEST_PDF and CAJONERA_TEST_VIDEO to local samples to test
    /// both optional tools without adding media or tools to normal builds.
    #[test]
    #[ignore = "requires pdfinfo, ffprobe and local sample paths"]
    fn properties_optional_readers() {
        for (var, mime, key) in [
            ("CAJONERA_TEST_PDF", "application/pdf", "pages"),
            ("CAJONERA_TEST_VIDEO", "video/mp4", "video"),
        ] {
            let path = std::env::var_os(var).expect("sample path");
            let rows = media(Path::new(&path), mime, || false).unwrap();
            assert!(rows.iter().any(|(name, _)| *name == key), "{rows:?}");
        }
    }
}
