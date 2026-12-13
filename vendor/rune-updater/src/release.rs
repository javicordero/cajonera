use crate::{Config, lockfile};
use aws_lc_rs::{digest, signature};
use semver::Version;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    time::Duration,
};

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub(crate) fn decode<const N: usize>(s: &str) -> Result<[u8; N]> {
    if !s.is_ascii() || s.len() != 2 * N {
        return Err("invalid hex".into());
    }
    let mut bytes = [0; N];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)?;
    }
    Ok(bytes)
}

pub(crate) struct Release {
    pub version: Version,
    size: u64,
    hash: [u8; 32],
}
impl Release {
    // One signed envelope prevents mixing a cached manifest with a newer signature.
    pub fn parse(c: &Config, bytes: &[u8]) -> Result<Self> {
        let (sig, payload) = bytes.split_at_checked(64).ok_or("short manifest")?;
        signature::UnparsedPublicKey::new(&signature::ED25519, c.key)
            .verify(payload, sig)
            .map_err(|_| "invalid update signature")?;
        let mut lines = std::str::from_utf8(payload)?.lines();
        if lines.next() != Some(c.target().as_str()) {
            return Err("wrong target".into());
        }
        let version = Version::parse(lines.next().ok_or("no version")?)?;
        let size = lines.next().ok_or("no size")?.parse()?;
        let hash = decode(lines.next().ok_or("no digest")?)?;
        if !version.pre.is_empty()
            || !version.build.is_empty()
            || !(1..=512 * 1024 * 1024).contains(&size)
            || lines.next().is_some()
        {
            return Err("invalid stable release".into());
        }
        Ok(Self {
            version,
            size,
            hash,
        })
    }
    pub fn verify(&self, path: &Path) -> Result<()> {
        if fs::metadata(path)?.len() != self.size {
            return Err("incorrect size".into());
        }
        if fingerprint(path)? != self.hash {
            return Err("incorrect digest".into());
        }
        Ok(())
    }
}

pub(crate) fn fingerprint(path: &Path) -> Result<[u8; 32]> {
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut file = File::open(path)?;
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finish().as_ref().try_into()?)
}

fn get(c: &Config, extension: &str, secs: u64) -> Result<impl Read> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(secs)))
        .build()
        .into();
    let response = agent
        .get(format!("{}/{}.{extension}", c.base, c.target()))
        .call()?;
    if response.status() != 200 {
        return Err("unexpected response".into());
    }
    Ok(response.into_body().into_reader())
}

pub(crate) fn check(c: &Config) -> Result<Option<Version>> {
    let lock = lockfile(&c.file("worker"))?;
    lock.try_lock()?;
    let mut bytes = Vec::new();
    get(c, "update", 20)?.take(4097).read_to_end(&mut bytes)?;
    if bytes.len() > 4096 {
        return Err("oversized manifest".into());
    }
    let r = Release::parse(c, &bytes)?;
    if r.version <= c.version {
        return Ok(None);
    }
    if r.verify(&c.file("payload")).is_err() {
        let part = c.file("download");
        let result = stage(&r, &part, get(c, "bin", 300)?);
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result?;
        fs::rename(part, c.file("payload"))?;
    }
    fs::write(c.file("manifest.tmp"), bytes)?;
    fs::rename(c.file("manifest.tmp"), c.file("manifest"))?;
    c.prepare_helper()?;
    Ok(Some(r.version))
}
fn stage(r: &Release, path: &Path, source: impl Read) -> Result<()> {
    let mut out = File::create(path)?;
    io::copy(&mut source.take(r.size + 1), &mut out)?;
    out.sync_all()?;
    drop(out);
    r.verify(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn only_a_signed_stable_manifest_for_this_target_can_stage_verified_bytes() {
        let pair = Ed25519KeyPair::generate().unwrap();
        let dir = std::env::temp_dir().join(format!("rune-update-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let c = Config {
            app: "fixture",
            version: Version::new(1, 0, 0),
            key: pair.public_key().as_ref().try_into().unwrap(),
            base: "https://example.invalid".into(),
            exe: dir.join("fixture"),
            dir: dir.clone(),
        };
        let signed = |target: &str, version: &str| {
            let payload = format!(
                "{target}\n{version}\n3\nba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n"
            );
            [pair.sign(payload.as_bytes()).as_ref(), payload.as_bytes()].concat()
        };
        let mut bytes = signed(&c.target(), "1.1.0");
        let release = Release::parse(&c, &bytes).unwrap();
        let output = dir.join("payload");
        for invalid in [b"ab".as_slice(), b"abd", b"abcd"] {
            assert!(stage(&release, &output, invalid).is_err());
        }
        stage(&release, &output, b"abc".as_slice()).unwrap();
        bytes[0] ^= 1;
        assert!(Release::parse(&c, &bytes).is_err());
        assert!(Release::parse(&c, &signed("other-linux-x86_64", "1.1.0")).is_err());
        assert!(Release::parse(&c, &signed(&c.target(), "2.0.0-rc.1")).is_err());
        fs::remove_file(output).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
