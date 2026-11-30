//! 素材库: every video, image and sound the user collected, shared by all projects on this computer
//! (docs/产品设计.md 6.0 / 7.0).
//!
//! The index is SQLite `library.db` in the library folder (default 文档\AICut\素材库). Each item is one row
//! holding its JSON, plus the columns used for de-duplication, so new fields never need a migration.
//! Local files stay where they are; downloads go to `<library>/<来源>/<作者>/<标题>.mp4`.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::{DateTime, Local};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::model::{new_id, Asset, AssetStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Local,
    Douyin,
    Stock,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Local, Source::Douyin, Source::Stock];
    pub fn label(self) -> &'static str {
        match self {
            Source::Local => t!("本地"),
            Source::Douyin => t!("抖音"),
            Source::Stock => t!("正版素材"),
        }
    }
    /// Short corner badge on cards.
    pub fn badge(self) -> &'static str {
        match self {
            Source::Local => t!("本地"),
            Source::Douyin => t!("抖音"),
            Source::Stock => t!("正版"),
        }
    }
    /// Its folder in the library (a name on disk: not translated).
    fn folder(self) -> &'static str {
        match self {
            Source::Local => "本地",
            Source::Douyin => "抖音",
            Source::Stock => "正版素材",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Source::Local => "local",
            Source::Douyin => "douyin",
            Source::Stock => "stock",
        }
    }
}

/// 授权状态 (docs/产品设计.md 7.0.6). Every state can be imported, analysed, searched and edited; only export
/// asks about 「未确认」.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum License {
    /// 自有: a file from the user's own computer.
    Own,
    /// Someone else's work, not confirmed yet.
    Unconfirmed,
    /// An online copy of the user's own work.
    MyWork,
    /// 已获授权, optionally from whom.
    Authorized {
        #[serde(default)]
        note: String,
    },
    /// 可商用 stock footage, with the licence name and page.
    Commercial {
        name: String,
        #[serde(default)]
        url: String,
    },
}

impl License {
    pub fn label(&self) -> &'static str {
        match self {
            License::Own => t!("自有"),
            License::Unconfirmed => t!("未确认授权"),
            License::MyWork => t!("我自己的作品"),
            License::Authorized { .. } => t!("已获授权"),
            License::Commercial { .. } => t!("可商用"),
        }
    }
    /// Fine to publish without asking again.
    pub fn cleared(&self) -> bool {
        !matches!(self, License::Unconfirmed)
    }
}

/// Where an online item came from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    #[serde(default)]
    pub link: String,
    /// 抖音 work id / Pexels video id.
    #[serde(default)]
    pub platform_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub author_url: String,
}

/// AI 分析 of one item.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum AiState {
    #[default]
    None,
    Queued,
    Running(f32),
    Done,
    Failed(String),
}

/// One spoken line, times relative to the item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibItem {
    /// File, local analysis (segments, thumbnails) and AI descriptions; `asset.id` is the item id.
    pub asset: Asset,
    pub source: Source,
    #[serde(default)]
    pub origin: Origin,
    pub license: License,
    /// Size + hash of the first and last MB; finds the same file imported twice.
    #[serde(default)]
    pub fingerprint: String,
    pub imported: DateTime<Local>,
    #[serde(default)]
    pub ai: AiState,
    /// Credits the last AI analysis cost.
    #[serde(default)]
    pub ai_credits: u32,
    /// AI summary of the whole item.
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub transcript: Vec<Line>,
    /// Folder ids.
    #[serde(default)]
    pub folders: Vec<String>,
    /// The file was downloaded into the library folder: removing the item removes the file.
    #[serde(default)]
    pub owned_file: bool,
    /// The file is not where the library expects it (checked when the library opens).
    #[serde(skip)]
    pub missing: bool,
}

impl LibItem {
    /// A video an older version cut by itself on import (into 1–8 s pieces, ~1750 for a 2½-hour file) and
    /// nobody has AI-analysed: read again so it is whole, with its picture changes kept as candidates.
    pub fn cut_by_old_import(&self) -> bool {
        self.asset.kind == super::model::AssetKind::Video
            && self.asset.is_ready()
            && self.asset.import_v < super::media::IMPORT_VERSION
            && self.asset.cut_by == super::model::CutBy::Scene
            && self.ai != AiState::Done
            && !self.missing
    }

    pub fn id(&self) -> &str {
        &self.asset.id
    }
    /// What to call the item: the online title, else the file name.
    pub fn title(&self) -> &str {
        if self.origin.title.trim().is_empty() {
            &self.asset.name
        } else {
            &self.origin.title
        }
    }
    pub fn analyzed(&self) -> bool {
        self.ai == AiState::Done
    }
    /// A new item for a local file (local analysis still to run).
    pub fn local(asset: Asset, fingerprint: String) -> Self {
        Self {
            asset,
            source: Source::Local,
            origin: Origin::default(),
            license: License::Own,
            fingerprint,
            imported: Local::now(),
            ai: AiState::None,
            ai_credits: 0,
            summary: String::new(),
            transcript: Vec::new(),
            folders: Vec::new(),
            owned_file: false,
            missing: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
}

/// What the left column of the library page filters by.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Source(Source),
    Folder(String),
    Unanalyzed,
    Analyzing,
    Unconfirmed,
    Missing,
}

impl Filter {
    pub fn matches(&self, it: &LibItem) -> bool {
        match self {
            Filter::All => true,
            Filter::Source(s) => it.source == *s,
            Filter::Folder(f) => it.folders.iter().any(|x| x == f),
            Filter::Unanalyzed => it.asset.kind != super::model::AssetKind::Audio && matches!(it.ai, AiState::None | AiState::Failed(_)),
            Filter::Analyzing => matches!(it.ai, AiState::Queued | AiState::Running(_)),
            Filter::Unconfirmed => it.license == License::Unconfirmed,
            Filter::Missing => it.missing,
        }
    }
}

pub enum Added {
    New(String),
    /// Already in the library (same file contents, or same online work).
    Existing(String),
}

impl Added {
    #[allow(dead_code)] // tests
    pub fn id(&self) -> &str {
        match self {
            Added::New(id) | Added::Existing(id) => id,
        }
    }
}

pub struct Library {
    pub root: PathBuf,
    conn: Connection,
    /// Newest first.
    pub items: Vec<LibItem>,
    pub folders: Vec<Folder>,
}

impl Library {
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root).with_context(|| t!("创建素材库文件夹失败：{path}", path = root.display()))?;
        let conn = Connection::open(root.join("library.db")).with_context(|| t!("打不开素材库：{path}", path = root.display()))?;
        conn.execute_batch(
            "pragma journal_mode = wal;
             pragma synchronous = normal;
             create table if not exists items (
                 id text primary key, fingerprint text not null default '', source text not null,
                 platform_id text not null default '', imported text not null, data text not null);
             create index if not exists items_fp on items (fingerprint);
             create table if not exists folders (id text primary key, name text not null, pos integer not null default 0);
             create table if not exists tasks (id text primary key, data text not null);
             create table if not exists meta (key text primary key, value text not null);",
        )?;
        let mut items = Vec::new();
        {
            let mut st = conn.prepare("select id, data from items order by imported desc")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (id, data) = row?;
                match serde_json::from_str::<LibItem>(&data) {
                    Ok(mut it) => {
                        // An analysis cut short by quitting starts again.
                        if matches!(it.asset.status, AssetStatus::Analyzing(_)) {
                            it.asset.status = AssetStatus::Queued;
                        }
                        if matches!(it.ai, AiState::Running(_)) {
                            it.ai = AiState::Queued;
                        }
                        it.missing = !it.asset.path.exists();
                        items.push(it);
                    }
                    Err(e) => log::warn!("library item {id} unreadable: {e}"),
                }
            }
        }
        let folders = {
            let mut st = conn.prepare("select id, name from folders order by pos, name")?;
            let rows = st.query_map([], |r| Ok(Folder { id: r.get(0)?, name: r.get(1)? }))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(Self { root: root.to_path_buf(), conn, items, folders })
    }

    pub fn get(&self, id: &str) -> Option<&LibItem> {
        self.items.iter().find(|i| i.id() == id)
    }

    pub fn by_fingerprint(&self, fp: &str) -> Option<&LibItem> {
        if fp.is_empty() {
            return None;
        }
        self.items.iter().find(|i| i.fingerprint == fp)
    }

    pub fn by_platform(&self, source: Source, platform_id: &str) -> Option<&LibItem> {
        if platform_id.is_empty() {
            return None;
        }
        self.items.iter().find(|i| i.source == source && i.origin.platform_id == platform_id)
    }

    fn write(&self, it: &LibItem) -> Result<()> {
        self.conn.execute(
            "insert into items (id, fingerprint, source, platform_id, imported, data) values (?1, ?2, ?3, ?4, ?5, ?6)
             on conflict (id) do update set fingerprint = ?2, source = ?3, platform_id = ?4, imported = ?5, data = ?6",
            params![it.id(), it.fingerprint, it.source.key(), it.origin.platform_id, it.imported.to_rfc3339(), serde_json::to_string(it)?],
        )?;
        Ok(())
    }

    /// Add a new item (newest first) or replace the one with the same id.
    pub fn put(&mut self, it: LibItem) -> Result<()> {
        self.write(&it)?;
        match self.items.iter_mut().find(|x| x.id() == it.id()) {
            Some(slot) => *slot = it,
            None => self.items.insert(0, it),
        }
        Ok(())
    }

    /// Change one item and save it. False when there is no such item.
    pub fn update(&mut self, id: &str, f: impl FnOnce(&mut LibItem)) -> Result<bool> {
        let Some(it) = self.items.iter_mut().find(|i| i.id() == id) else { return Ok(false) };
        f(it);
        let it = it.clone();
        self.write(&it)?;
        Ok(true)
    }

    /// A local file: an existing item with the same contents, or a new one waiting for local analysis.
    pub fn add_local(&mut self, path: &Path, fp: String) -> Result<Added> {
        if let Some(it) = self.by_fingerprint(&fp) {
            let id = it.id().to_string();
            // The same file found at a new place (moved, or a copy): use the reachable one.
            if it.missing && path.exists() {
                let p = path.to_path_buf();
                self.update(&id, |it| {
                    it.asset.path = p;
                    it.missing = false;
                })?;
            }
            return Ok(Added::Existing(id));
        }
        let asset = super::media::new_asset(path)?;
        let it = LibItem::local(asset, fp);
        let id = it.id().to_string();
        self.put(it)?;
        Ok(Added::New(id))
    }

    /// Remove an item. A file the library downloaded is deleted too unless `keep_file` (a project still uses
    /// it); the user's own files are never touched.
    pub fn remove(&mut self, id: &str, keep_file: bool) -> Result<Option<LibItem>> {
        let Some(i) = self.items.iter().position(|x| x.id() == id) else { return Ok(None) };
        self.conn.execute("delete from items where id = ?1", params![id])?;
        let it = self.items.remove(i);
        if !keep_file && it.owned_file && it.asset.path.starts_with(&self.root) {
            fs::remove_file(&it.asset.path).ok();
        }
        Ok(Some(it))
    }

    // ---------------------------------------------------------------- folders

    pub fn create_folder(&mut self, name: &str) -> Result<String> {
        let name = name.trim();
        let name = if name.is_empty() { t!("新建文件夹") } else { name };
        let id = new_id("f");
        let pos = self.folders.len() as i64;
        self.conn.execute("insert into folders (id, name, pos) values (?1, ?2, ?3)", params![id, name, pos])?;
        self.folders.push(Folder { id: id.clone(), name: name.to_string() });
        Ok(id)
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        self.conn.execute("update folders set name = ?2 where id = ?1", params![id, name])?;
        if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
            f.name = name.to_string();
        }
        Ok(())
    }

    /// Delete a folder; its items stay in the library.
    pub fn delete_folder(&mut self, id: &str) -> Result<()> {
        self.conn.execute("delete from folders where id = ?1", params![id])?;
        self.folders.retain(|f| f.id != id);
        let ids: Vec<String> = self.items.iter().filter(|i| i.folders.iter().any(|f| f == id)).map(|i| i.id().to_string()).collect();
        for i in ids {
            self.update(&i, |it| it.folders.retain(|f| f != id))?;
        }
        Ok(())
    }

    pub fn set_folder(&mut self, ids: &[String], folder: &str, on: bool) -> Result<()> {
        for id in ids {
            self.update(id, |it| {
                let has = it.folders.iter().any(|f| f == folder);
                if on && !has {
                    it.folders.push(folder.to_string());
                } else if !on && has {
                    it.folders.retain(|f| f != folder);
                }
            })?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------- tasks and settings

    pub fn save_task(&self, id: &str, json: &str) -> Result<()> {
        self.conn.execute("insert into tasks (id, data) values (?1, ?2) on conflict (id) do update set data = ?2", params![id, json])?;
        Ok(())
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        self.conn.execute("delete from tasks where id = ?1", params![id])?;
        Ok(())
    }

    pub fn load_tasks(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("select data from tasks")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn meta(&self, key: &str) -> Option<String> {
        self.conn.query_row("select value from meta where key = ?1", params![key], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("insert into meta (key, value) values (?1, ?2) on conflict (key) do update set value = ?2", params![key, value])?;
        Ok(())
    }

    // ---------------------------------------------------------------- files

    /// Folder for a download: `<library>/抖音/<作者>` or `<library>/正版素材/<作者>`.
    pub fn download_dir(&self, source: Source, author: &str) -> PathBuf {
        let author = safe_name(author, 40);
        self.root.join(source.folder()).join(if author.is_empty() { "未知作者".to_string() } else { author })
    }

    /// Space taken by files the library downloaded (local files are only referenced).
    pub fn download_bytes(&self) -> u64 {
        self.items.iter().filter(|i| i.owned_file).map(|i| i.asset.size_bytes).sum()
    }

    /// How many items each filter shows.
    pub fn count(&self, f: &Filter) -> usize {
        self.items.iter().filter(|i| f.matches(i)).count()
    }
}

/// `<size in hex>-<sha256 of the first and last MB, 16 bytes in hex>`: equal for the same file contents
/// wherever the file lives, cheap for multi-GB videos.
pub fn fingerprint(path: &Path) -> Result<String> {
    const CHUNK: u64 = 1 << 20;
    let mut f = fs::File::open(path).with_context(|| t!("读不了文件：{path}", path = path.display()))?;
    let size = f.metadata()?.len();
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK.min(size) as usize];
    f.read_exact(&mut buf)?;
    h.update(&buf);
    if size > CHUNK {
        let tail = CHUNK.min(size - CHUNK);
        f.seek(SeekFrom::End(-(tail as i64)))?;
        let mut buf = vec![0u8; tail as usize];
        f.read_exact(&mut buf)?;
        h.update(&buf);
    }
    let d = h.finalize();
    let hex: String = d[..16].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{size:x}-{hex}"))
}

/// A file or folder name that Windows accepts: no reserved characters, no trailing dots or spaces,
/// at most `max` characters. Empty when nothing usable is left.
pub fn safe_name(s: &str, max: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { ' ' } else { c })
        .collect();
    let mut out: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect();
    while out.ends_with(['.', ' ']) {
        out.pop();
    }
    let upper = out.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit())) {
        out.insert(0, '_');
    }
    out
}

/// Media files under `paths`; folders are searched with all their subfolders. Sorted per folder.
pub fn collect_media(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        if depth > 12 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            let hidden = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            if p.is_dir() {
                walk(&p, out, depth + 1);
            } else if super::model::kind_for_path(&p).is_some() {
                out.push(p);
            }
        }
    }
    for p in paths {
        if p.is_dir() {
            walk(p, &mut files, 0);
        } else if super::model::kind_for_path(p).is_some() {
            files.push(p.clone());
        } else {
            skipped.push(p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        }
    }
    (files, skipped)
}

#[cfg(test)]
mod tests {
    /// A library item saved by an older version (no cut_by / import_v yet, cut into many pieces) is read again;
    /// AI-analysed ones, new imports and images are left alone.
    #[test]
    fn old_imports_are_read_again() {
        let mut a = crate::core::media::new_asset(std::path::Path::new("a.mp4")).unwrap();
        a.status = crate::core::model::AssetStatus::Ready;
        a.duration = 20.;
        a.segments = crate::core::segments::from_ranges(&a.id, &[(0., 5.), (5., 10.), (10., 20.)]);
        let mut v = serde_json::to_value(LibItem::local(a, "fp".into())).unwrap();
        let asset = v["asset"].as_object_mut().unwrap();
        asset.remove("cut_by");
        asset.remove("import_v");
        asset.remove("cuts");
        let old: LibItem = serde_json::from_value(v).unwrap();
        assert_eq!(old.asset.cut_by, crate::core::model::CutBy::Scene);
        assert!(old.cut_by_old_import());
        let mut done = old.clone();
        done.ai = AiState::Done;
        assert!(!done.cut_by_old_import(), "AI descriptions are kept");
        let mut new = old.clone();
        new.asset.import_v = crate::core::media::IMPORT_VERSION;
        assert!(!new.cut_by_old_import());
        let mut hand = old.clone();
        hand.asset.cut_by = crate::core::model::CutBy::Hand;
        assert!(!hand.cut_by_old_import(), "cut by hand stays");
        let mut img = old;
        img.asset.kind = crate::core::model::AssetKind::Image;
        assert!(!img.cut_by_old_import());
    }

    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn fingerprint_same_contents_same_print() {
        let d = tempfile::tempdir().unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        write(&d.path().join("a.mp4"), &big);
        write(&d.path().join("sub/b.mp4"), &big);
        let mut other = big.clone();
        *other.last_mut().unwrap() ^= 1;
        write(&d.path().join("c.mp4"), &other);
        write(&d.path().join("small.jpg"), b"tiny");
        let a = fingerprint(&d.path().join("a.mp4")).unwrap();
        assert_eq!(a, fingerprint(&d.path().join("sub/b.mp4")).unwrap());
        assert_ne!(a, fingerprint(&d.path().join("c.mp4")).unwrap(), "tail differs");
        assert!(fingerprint(&d.path().join("small.jpg")).unwrap().starts_with("4-"));
    }

    #[test]
    fn collect_walks_subfolders_and_skips_others() {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("shoot/a.mp4"), b"x");
        write(&d.path().join("shoot/day2/b.MOV"), b"x");
        write(&d.path().join("shoot/.hidden/c.mp4"), b"x");
        write(&d.path().join("shoot/notes.txt"), b"x");
        write(&d.path().join("song.mp3"), b"x");
        write(&d.path().join("doc.pdf"), b"x");
        let (files, skipped) = collect_media(&[d.path().join("shoot"), d.path().join("song.mp3"), d.path().join("doc.pdf")]);
        let names: Vec<String> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, ["a.mp4", "b.MOV", "song.mp3"]);
        assert_eq!(skipped, ["doc.pdf"]);
    }

    #[test]
    fn library_add_dedup_reopen_folders_remove() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("素材库");
        let f1 = d.path().join("营地实拍 A.mp4");
        let f2 = d.path().join("copy/营地实拍 A.mp4");
        write(&f1, b"same bytes");
        write(&f2, b"same bytes");
        let mut lib = Library::open(&root).unwrap();
        let a = lib.add_local(&f1, fingerprint(&f1).unwrap()).unwrap();
        assert!(matches!(a, Added::New(_)));
        let b = lib.add_local(&f2, fingerprint(&f2).unwrap()).unwrap();
        assert!(matches!(&b, Added::Existing(id) if id == a.id()), "same contents → same item");
        assert_eq!(lib.items.len(), 1);
        let id = a.id().to_string();
        assert_eq!(lib.get(&id).unwrap().license, License::Own);

        let folder = lib.create_folder("营地实拍").unwrap();
        lib.set_folder(&[id.clone()], &folder, true).unwrap();
        lib.update(&id, |it| {
            it.ai = AiState::Running(0.4);
            it.asset.segments.push(crate::core::model::Segment { id: "s1".into(), description: "杯口冒热气".into(), ..Default::default() });
        })
        .unwrap();
        lib.set_meta("migrated", "1").unwrap();
        lib.save_task("t1", "{\"x\":1}").unwrap();
        drop(lib);

        // everything comes back after reopening; an interrupted analysis is queued again
        let mut lib = Library::open(&root).unwrap();
        let it = lib.get(&id).unwrap();
        assert_eq!(it.folders, [folder.clone()]);
        assert_eq!(it.ai, AiState::Queued);
        assert_eq!(it.asset.segments[0].description, "杯口冒热气");
        assert_eq!(lib.folders, [Folder { id: folder.clone(), name: "营地实拍".into() }]);
        assert_eq!(lib.meta("migrated").as_deref(), Some("1"));
        assert_eq!(lib.load_tasks().unwrap(), ["{\"x\":1}"]);
        assert_eq!(lib.count(&Filter::Folder(folder.clone())), 1);
        assert_eq!(lib.count(&Filter::Analyzing), 1);

        // a moved file is found again by its contents
        fs::remove_file(&f1).unwrap();
        let mut lib = Library::open(&root).unwrap();
        assert!(lib.get(&id).unwrap().missing);
        lib.add_local(&f2, fingerprint(&f2).unwrap()).unwrap();
        assert!(!lib.get(&id).unwrap().missing);
        assert_eq!(lib.get(&id).unwrap().asset.path, f2);

        lib.delete_folder(&folder).unwrap();
        assert!(lib.get(&id).unwrap().folders.is_empty());
        lib.remove(&id, false).unwrap();
        assert!(f2.exists(), "the user's own file is never deleted");
        assert!(Library::open(&root).unwrap().items.is_empty());
    }

    #[test]
    fn removing_a_download_deletes_its_file() {
        let d = tempfile::tempdir().unwrap();
        let mut lib = Library::open(d.path()).unwrap();
        let file = lib.download_dir(Source::Douyin, "山野/慢生活").join("周末.mp4");
        assert!(file.starts_with(d.path().join("抖音").join("山野 慢生活")));
        write(&file, b"video");
        let mut it = LibItem::local(crate::core::media::new_asset(&file).unwrap(), fingerprint(&file).unwrap());
        it.source = Source::Douyin;
        it.license = License::Unconfirmed;
        it.owned_file = true;
        it.origin.platform_id = "7438".into();
        let id = it.id().to_string();
        lib.put(it).unwrap();
        assert!(lib.by_platform(Source::Douyin, "7438").is_some());
        assert!(lib.by_platform(Source::Stock, "7438").is_none());
        assert_eq!(lib.count(&Filter::Unconfirmed), 1);
        lib.put(lib.get(&id).unwrap().clone()).unwrap();
        lib.remove(&id, true).unwrap();
        assert!(file.exists(), "kept while a project uses it");
        let mut it = LibItem::local(crate::core::media::new_asset(&file).unwrap(), fingerprint(&file).unwrap());
        it.owned_file = true;
        let id = it.id().to_string();
        lib.put(it).unwrap();
        lib.remove(&id, false).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("周末，带杯好咖啡上山 #露营 #手冲", 60), "周末，带杯好咖啡上山 #露营 #手冲");
        assert_eq!(safe_name("a/b\\c:d*e?f\"g<h>i|j", 60), "a b c d e f g h i j");
        assert_eq!(safe_name("  结尾点...  ", 60), "结尾点");
        assert_eq!(safe_name("CON", 60), "_CON");
        assert_eq!(safe_name("一二三四五六", 4), "一二三四");
        assert_eq!(safe_name("\n\t", 10), "");
    }
}
