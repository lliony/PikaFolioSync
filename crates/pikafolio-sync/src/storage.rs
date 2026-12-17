use super::id;
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
pub const BLOCK: u64 = 4 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub hash: String,
}
#[derive(Serialize, Clone)]
pub struct Slot {
    pub id: String,
    pub offset: u64,
    pub skip: bool,
    #[serde(skip)]
    pub entry: Entry,
    #[serde(skip)]
    part: PathBuf,
}
#[derive(Serialize, Clone, Default)]
pub struct Batch {
    pub id: String,
    pub files: Vec<Slot>,
    #[serde(skip)]
    pub paths: Vec<PathBuf>,
    pub done: bool,
    #[serde(skip)]
    published: std::collections::HashSet<PathBuf>,
    #[serde(skip)]
    root: PathBuf,
}
pub fn digest(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    io::copy(&mut File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
fn valid(name: &str) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    let ext = name
        .rsplit_once('.')
        .map(|p| p.1.to_ascii_lowercase())
        .unwrap_or_default();
    let extensions = "jpg jpeg png webp heic heif gif bmp avif jxl tif tiff dng arw raf nef nrw cr2 cr3 crw orf rw2 pef srw raw rwl 3fr iiq erf mos mef mrw dcr kdc x3f srf sr2 ptx r3d kick mov mp4";
    name.len() <= 1024
        && parts.len() <= 24
        && extensions.split_whitespace().any(|x| x == ext)
        && parts.iter().all(|p| {
            let base = p.split('.').next().unwrap().trim().to_ascii_uppercase();
            !p.is_empty()
                && p.len() <= 240
                && !p.starts_with('.')
                && !p.ends_with([' ', '.'])
                && !p.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
                && !p.chars().any(char::is_control)
                && !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(base.len() == 4
                    && (base.starts_with("COM") || base.starts_with("LPT"))
                    && base.ends_with(|ch: char| ch.is_ascii_digit()))
        })
}
fn check_header(path: &Path, name: &str) -> Result<()> {
    let mut bytes = [0u8; 32];
    let n = File::open(path)?.read(&mut bytes)?;
    let b = &bytes[..n];
    let tiff = b.starts_with(b"II") || b.starts_with(b"MM");
    let iso = b.get(4..8) == Some(b"ftyp");
    let matched = match name
        .rsplit('.')
        .next()
        .unwrap()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpeg" | "jpg" => b.starts_with(&[255, 216, 255]),
        "png" => b.starts_with(b"\x89PNG\r\n\x1a\n"),
        "webp" => b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP"),
        "bmp" => b.starts_with(b"BM"),
        "gif" => b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a"),
        "jxl" => b.starts_with(&[255, 10]) || b.get(4..8) == Some(b"JXL "),
        "tiff" | "tif" | "dng" | "cr2" | "arw" | "nef" | "orf" | "rw2" => tiff,
        "raf" => b.starts_with(b"FUJIFILMCCD-RAW"),
        "mov" | "mp4" => iso || matches!(b.get(4..8), Some(b"moov" | b"wide" | b"mdat")),
        "heic" | "heif" | "avif" | "cr3" => iso,
        _ => {
            tiff || iso
                || b.starts_with(b"FOVb")
                || b.starts_with(b"\0MRM")
                || b.get(4..8) == Some(b"RED1")
        }
    };
    ensure!(matched, "文件头与扩展名不符");
    Ok(())
}
fn directory(root: &Path, rel: &Path) -> Result<PathBuf> {
    let mut dir = root.to_owned();
    for component in rel.iter() {
        dir.push(component);
        if !dir.try_exists()? {
            fs::create_dir(&dir)?
        }
        ensure!(
            dir.symlink_metadata()?.is_dir() && dir.canonicalize()?.starts_with(root),
            "非法目录"
        );
    }
    Ok(dir)
}
fn cached(db: &Connection, p: &Path) -> Result<String> {
    let m = p.metadata()?;
    let key = format!("{}:{}:{:?}", p.display(), m.len(), m.modified()?);
    if let Ok(hash) = db.query_row("SELECT hash FROM cache WHERE key=?", [&key], |r| r.get(0)) {
        return Ok(hash);
    }
    let hash = digest(p)?;
    db.execute("INSERT OR REPLACE INTO cache VALUES (?,?)", (&key, &hash))?;
    Ok(hash)
}
impl Batch {
    pub fn create(target: &Path, db_path: &Path, entries: Vec<Entry>) -> Result<Self> {
        ensure!(
            !entries.is_empty() && entries.len() <= 10000,
            "文件数量不正确"
        );
        for e in &entries {
            ensure!(
                valid(&e.name)
                    && e.size > 0
                    && e.size <= 64 * 1024 * 1024 * 1024
                    && e.hash.len() == 64
                    && e.hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "文件名、类型或大小不合法"
            )
        }
        let root = directory(&target.canonicalize()?, Path::new("快传收件箱"))?;
        let stage = directory(&root, Path::new(".pika-parts"))?;
        let db = Connection::open(db_path)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS cache(key TEXT PRIMARY KEY,hash TEXT);
 CREATE TABLE IF NOT EXISTS resume(key TEXT PRIMARY KEY,part TEXT,updated INTEGER);",
        )?;
        let mut sizes: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        for item in walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_entry(|e| e.path() != stage)
            .flatten()
        {
            if item.file_type().is_file() {
                sizes
                    .entry(item.metadata()?.len())
                    .or_default()
                    .push(item.into_path());
            }
        }
        let mut batch = Self {
            id: id(),
            root,
            ..Default::default()
        };
        let mut need = 0;
        let now = chrono::Utc::now().timestamp();
        for row in db
            .prepare("SELECT part FROM resume WHERE updated<?")?
            .query_map([now - 86400], |r| r.get::<_, String>(0))?
        {
            let p = PathBuf::from(row?);
            if p.parent() == Some(&stage) && p.extension().is_some_and(|x| x == "part") {
                let _ = fs::remove_file(p);
            }
        }
        db.execute(
            "DELETE FROM resume WHERE updated<? AND substr(part,1,length(?))=?",
            (
                now - 86400,
                stage.to_string_lossy(),
                stage.to_string_lossy(),
            ),
        )?;
        // 同一大小的候选只查询、计算一次，避免批量重传时逐对查库。
        let db = db.unchecked_transaction()?;
        let mut seen = std::collections::HashSet::new();
        for entry in entries {
            if let Some(paths) = sizes.remove(&entry.size) {
                for p in paths {
                    if let Ok(hash) = cached(&db, &p) {
                        seen.insert(hash);
                    }
                }
            }
            let skip = !seen.insert(entry.hash.clone());
            let key = format!("{}:{}", stage.display(), entry.hash);
            let existing: Option<String> = db
                .query_row("SELECT part FROM resume WHERE key=?", [&key], |r| r.get(0))
                .ok();
            let part = existing
                .map(PathBuf::from)
                .filter(|p| p.parent() == Some(&stage))
                .unwrap_or_else(|| stage.join(format!("{}.part", id())));
            let offset = if skip {
                entry.size
            } else {
                db.execute(
                    "INSERT OR REPLACE INTO resume VALUES(?,?,?)",
                    (key, part.to_string_lossy(), now),
                )?;
                if part.try_exists()? {
                    ensure!(part.symlink_metadata()?.is_file());
                    let n = part.metadata()?.len();
                    if n == entry.size {
                        n
                    } else {
                        let n = n.min(entry.size) / BLOCK * BLOCK;
                        File::options().write(true).open(&part)?.set_len(n)?;
                        n
                    }
                } else {
                    0
                }
            };
            need += entry.size - offset;
            batch.files.push(Slot {
                id: id(),
                offset,
                skip,
                entry,
                part,
            });
        }
        ensure!(
            fs2::available_space(&stage)? > need + 16 * 1024 * 1024,
            "空间不足"
        );
        db.commit()?;
        Ok(batch)
    }
    pub fn put(&mut self, file: &str, index: u64, data: &[u8]) -> Result<u64> {
        ensure!(!self.done);
        let s = self
            .files
            .iter_mut()
            .find(|s| s.id == file && !s.skip)
            .context("未知文件")?;
        let start = index.checked_mul(BLOCK).context("块编号错误")?;
        ensure!(
            start < s.entry.size
                && start <= s.offset
                && data.len() as u64 == (s.entry.size - start).min(BLOCK),
            "分块大小或顺序错误"
        );
        if start == s.offset {
            ensure!(s.part.parent().unwrap().canonicalize()? == self.root.join(".pika-parts"));
            if s.part.try_exists()? {
                ensure!(s.part.symlink_metadata()?.is_file())
            }
            let mut f = if start == 0 {
                File::options()
                    .create_new(true)
                    .write(true)
                    .open(&s.part)
                    .or_else(|e| {
                        if e.kind() == io::ErrorKind::AlreadyExists
                            && s.part.symlink_metadata()?.is_file()
                        {
                            File::options().write(true).open(&s.part)
                        } else {
                            Err(e)
                        }
                    })?
            } else {
                File::options().append(true).open(&s.part)?
            };
            ensure!(f.metadata()?.len() == start);
            f.write_all(data)?;
            s.offset += data.len() as u64;
        }
        Ok(s.offset)
    }
    pub fn finish(&mut self) -> Result<Vec<PathBuf>> {
        if self.done {
            return Ok(self.paths.clone());
        }
        for s in self.files.iter_mut().filter(|s| !s.skip) {
            ensure!(s.offset == s.entry.size, "文件尚未传完");
            if digest(&s.part)? != s.entry.hash {
                fs::remove_file(&s.part)?;
                s.offset = 0;
                anyhow::bail!("校验失败，请重传")
            }
            check_header(&s.part, &s.entry.name)?;
        }
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let mut groups: HashMap<PathBuf, Vec<&Slot>> = HashMap::new();
        for s in self.files.iter().filter(|s| !s.skip) {
            groups
                .entry(Path::new(&s.entry.name).with_extension(""))
                .or_default()
                .push(s);
        }
        for (stem, group) in groups {
            if self.published.contains(&stem) {
                continue;
            }
            let dir = directory(&self.root, &Path::new(&day).join(stem.parent().unwrap()))?;
            let base = stem.file_name().unwrap().to_string_lossy();
            let mut suffix = 0;
            let outputs = loop {
                let mut outputs = vec![];
                for s in &group {
                    let ext = Path::new(&s.entry.name)
                        .extension()
                        .context("扩展名错误")?
                        .to_string_lossy();
                    let mut n = suffix;
                    loop {
                        let p = dir.join(if n == 0 {
                            format!("{base}.{ext}")
                        } else {
                            format!("{base} ({n}).{ext}")
                        });
                        if !outputs.iter().any(|x: &PathBuf| {
                            x.to_string_lossy()
                                .eq_ignore_ascii_case(&p.to_string_lossy())
                        }) {
                            outputs.push(p);
                            break;
                        }
                        n += 1;
                    }
                }
                if outputs.iter().all(|p| !p.try_exists().unwrap_or(true)) {
                    break outputs;
                }
                suffix += 1;
                ensure!(suffix < 10000, "同名文件过多");
            };
            let previous = self.paths.len();
            for (s, p) in group.iter().zip(outputs) {
                // 只创建新目录项，不覆盖并发写入的同名文件。
                if let Err(e) = fs::hard_link(&s.part, &p) {
                    for created in self.paths.drain(previous..) {
                        let _ = fs::remove_file(created);
                    }
                    return Err(e).context("接收磁盘需支持硬链接");
                }
                self.paths.push(p);
            }
            self.published.insert(stem);
        }
        self.done = true;
        for s in self.files.iter().filter(|s| !s.skip) {
            let _ = fs::remove_file(&s.part);
        }
        Ok(self.paths.clone())
    }
}
