//! Where things live, and loading/saving projects and settings.
//!
//! Local data:  <AppData>/AICut/aicut.db (SQLite) — settings, and every project's data
//! Projects:    <Documents>/AICut/Projects/<id>/ — files a project makes (配音, AI 补镜…)
//! Library:     <Documents>/AICut/素材库/library.db (+ downloaded files)
//! Cache:       <LocalAppData>/AICut/cache/<asset id>/…  (posters, filmstrips, segment thumbs)
//! The three folders can be moved in 设置 (`move_location`); paths stored in the databases follow.
//! Older versions kept settings.json and Projects/<id>/project.json: imported once, then renamed *.imported.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context as _, Result};
use chrono::Local;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::model::{new_id, Aspect, Project, ProjectSummary, PROJECT_VERSION};

#[derive(Clone, Debug)]
pub struct Store {
    /// Folders the projects keep their files in.
    pub projects_dir: PathBuf,
    /// 素材库 (library.db + downloads): next to the projects folder, 文档\AICut\素材库 by default.
    pub library_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// aicut.db: settings and projects.
    #[allow(dead_code)]
    pub db_path: PathBuf,
    db: Arc<Mutex<Connection>>,
}

/// A folder 设置 can move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Projects,
    Library,
    Cache,
}

impl Location {
    fn key(self) -> &'static str {
        match self {
            Location::Projects => "dir_projects",
            Location::Library => "dir_library",
            Location::Cache => "dir_cache",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    /// "dark" | "light"
    pub theme: String,
    pub export_dir: Option<PathBuf>,
    /// None until the user answers the first-export question.
    pub backup_to_cloud: Option<bool>,
    #[serde(default)]
    pub api: ApiSettings,
    #[serde(default)]
    pub library: LibrarySettings,
    #[serde(default)]
    pub export: ExportDefaults,
    #[serde(default)]
    pub update: UpdateSettings,
}

/// 设置 · 导出: what the export dialog starts with (it remembers the last choices).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportDefaults {
    pub resolution: super::render::Resolution,
    pub fps: u32,
    pub burn_subs: bool,
    pub srt: bool,
    pub loudnorm: bool,
}

impl Default for ExportDefaults {
    fn default() -> Self {
        Self { resolution: super::render::Resolution::P1080, fps: 30, burn_subs: true, srt: true, loudnorm: true }
    }
}

/// 设置 · 素材库.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    /// AI 分析 new videos right after import (needs the backend; costs credits). Off by default.
    pub auto_analyze: bool,
    /// At most this many automatic analyses a day; 0 = no limit.
    pub auto_daily: u32,
    /// Copy imported local files into the library folder instead of using them where they are.
    pub copy_local: bool,
    /// Downloads running at the same time.
    pub downloads: u32,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self { auto_analyze: false, auto_daily: 20, copy_local: false, downloads: 3 }
    }
}

/// 设置 · 关于: in-app updates (core/update.rs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check after start (and every few hours) and download in the background; installing always asks.
    pub auto: bool,
    pub channel: super::update::Channel,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto: true, channel: super::update::Channel::Stable }
    }
}

/// The AICut backend (docs/后端接口.md). Empty base_url = not connected.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ApiSettings {
    pub base_url: String,
    pub token: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { theme: "dark".into(), export_dir: None, backup_to_cloud: None, api: ApiSettings::default(), library: LibrarySettings::default(), export: ExportDefaults::default(), update: UpdateSettings::default() }
    }
}

impl Store {
    /// Standard per-user locations (or where the user moved them).
    pub fn default_locations() -> Self {
        let docs = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let local = dirs::data_local_dir().unwrap_or_else(|| docs.clone());
        let config = dirs::config_dir().unwrap_or_else(|| local.clone());
        let base = docs.join("AICut");
        Self::open(base.join("Projects"), base.join("素材库"), local.join("AICut").join("cache"), config.join("AICut"))
    }

    /// A store under one folder (tests, `AICUT_HOME`): `settings_path`'s folder holds aicut.db.
    pub fn at(projects_dir: PathBuf, cache_dir: PathBuf, settings_path: PathBuf) -> Self {
        let library_dir = projects_dir.parent().map(|p| p.join("素材库")).unwrap_or_else(|| projects_dir.join("素材库"));
        let data = settings_path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        Self::open(projects_dir, library_dir, cache_dir, data)
    }

    fn open(projects_dir: PathBuf, library_dir: PathBuf, cache_dir: PathBuf, data_dir: PathBuf) -> Self {
        fs::create_dir_all(&data_dir).ok();
        let db_path = data_dir.join("aicut.db");
        let conn = Connection::open(&db_path)
            .and_then(|c| {
                c.execute_batch(
                    "pragma journal_mode = wal;
                     pragma synchronous = normal;
                     create table if not exists kv (key text primary key, value text not null);
                     create table if not exists projects (id text primary key, name text not null, modified text not null, data text not null);",
                )?;
                Ok(c)
            })
            .unwrap_or_else(|e| {
                log::error!("aicut.db: {e} — keeping data in memory this time");
                let c = Connection::open_in_memory().expect("in-memory database");
                c.execute_batch("create table kv (key text primary key, value text not null); create table projects (id text primary key, name text not null, modified text not null, data text not null);").ok();
                c
            });
        let mut st = Self { projects_dir, library_dir, cache_dir, db_path, db: Arc::new(Mutex::new(conn)) };
        // folders moved in 设置
        for loc in [Location::Projects, Location::Library, Location::Cache] {
            if let Some(p) = st.kv(loc.key()) {
                *st.dir_mut(loc) = PathBuf::from(p);
            }
        }
        st.import_old_files(&data_dir.join("settings.json"));
        st
    }

    fn kv(&self, key: &str) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row("select value from kv where key = ?1", [key], |r| r.get(0)).optional().ok().flatten()
    }

    fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        let db = self.db.lock().unwrap();
        db.execute("insert into kv (key, value) values (?1, ?2) on conflict (key) do update set value = excluded.value", params![key, value])?;
        Ok(())
    }

    fn dir_mut(&mut self, loc: Location) -> &mut PathBuf {
        match loc {
            Location::Projects => &mut self.projects_dir,
            Location::Library => &mut self.library_dir,
            Location::Cache => &mut self.cache_dir,
        }
    }

    pub fn dir(&self, loc: Location) -> &Path {
        match loc {
            Location::Projects => &self.projects_dir,
            Location::Library => &self.library_dir,
            Location::Cache => &self.cache_dir,
        }
    }

    /// settings.json and Projects/<id>/project.json from older versions go into aicut.db once; the files are
    /// renamed *.imported (kept as a backup).
    fn import_old_files(&self, settings_json: &Path) {
        if self.kv("imported_files").is_some() {
            return;
        }
        if self.kv("settings").is_none() {
            if let Ok(b) = fs::read(settings_json) {
                if let Ok(st) = serde_json::from_slice::<Settings>(&b) {
                    if self.save_settings(&st).is_ok() {
                        fs::rename(settings_json, settings_json.with_extension("json.imported")).ok();
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir(&self.projects_dir) {
            for e in entries.flatten() {
                let file = e.path().join("project.json");
                let Ok(b) = fs::read(&file) else { continue };
                match serde_json::from_slice::<Project>(&b) {
                    Ok(p) => {
                        if self.save_project_row(&p).is_ok() {
                            fs::rename(&file, file.with_extension("json.imported")).ok();
                        }
                    }
                    Err(err) => log::warn!("old project {}: {err}", file.display()),
                }
            }
        }
        self.set_kv("imported_files", "1").ok();
    }

    #[allow(dead_code)] // used by the exporter (next version)
    pub fn default_export_dir(&self) -> PathBuf {
        self.projects_dir.parent().map(|p| p.join("导出")).unwrap_or_else(|| self.projects_dir.join("导出"))
    }

    pub fn project_dir(&self, id: &str) -> PathBuf {
        self.projects_dir.join(id)
    }

    pub fn asset_cache(&self, asset_id: &str) -> PathBuf {
        self.cache_dir.join(asset_id)
    }

    pub fn load_settings(&self) -> Settings {
        self.kv("settings").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        self.set_kv("settings", &serde_json::to_string(s)?)
    }

    pub fn create_project(&self, name: &str) -> Result<Project> {
        let now = Local::now();
        let p = Project {
            version: PROJECT_VERSION,
            id: new_id("p"),
            name: name.to_string(),
            created: now,
            modified: now,
            brief: Default::default(),
            assets: Vec::new(),
            pinned: Vec::new(),
            timeline: Default::default(),
            exports: Vec::new(),
            reference: None,
            extracts: Vec::new(),
        };
        self.save_project(&p)?;
        Ok(p)
    }

    fn save_project_row(&self, p: &Project) -> Result<()> {
        let data = serde_json::to_string(p)?;
        let db = self.db.lock().unwrap();
        db.execute(
            "insert into projects (id, name, modified, data) values (?1, ?2, ?3, ?4)
             on conflict (id) do update set name = excluded.name, modified = excluded.modified, data = excluded.data",
            params![p.id, p.name, p.modified.to_rfc3339(), data],
        )
        .context("保存项目失败")?;
        Ok(())
    }

    pub fn save_project(&self, p: &Project) -> Result<()> {
        // the project's own files (配音, AI 补镜…) go in its folder
        let dir = self.project_dir(&p.id);
        fs::create_dir_all(&dir).with_context(|| format!("创建项目目录失败：{}", dir.display()))?;
        self.save_project_row(p)
    }

    pub fn load_project(&self, id: &str) -> Result<Project> {
        let data: Option<String> = {
            let db = self.db.lock().unwrap();
            db.query_row("select data from projects where id = ?1", [id], |r| r.get(0)).optional()?
        };
        let data = data.with_context(|| format!("没有这个项目：{id}"))?;
        serde_json::from_str(&data).with_context(|| format!("项目数据损坏：{id}"))
    }

    pub fn delete_project(&self, id: &str) -> Result<()> {
        {
            let db = self.db.lock().unwrap();
            db.execute("delete from projects where id = ?1", [id])?;
        }
        let dir = self.project_dir(id);
        if dir.is_dir() {
            fs::remove_dir_all(&dir).with_context(|| format!("删除项目文件失败：{}", dir.display()))?;
        }
        Ok(())
    }

    /// All projects, most recently modified first. Unreadable rows are skipped.
    pub fn list_projects(&self) -> Vec<ProjectSummary> {
        let rows: Vec<String> = {
            let db = self.db.lock().unwrap();
            let Ok(mut stmt) = db.prepare("select data from projects") else { return Vec::new() };
            stmt.query_map([], |r| r.get::<_, String>(0)).map(|it| it.flatten().collect()).unwrap_or_default()
        };
        let mut out: Vec<ProjectSummary> = rows
            .iter()
            .filter_map(|d| serde_json::from_str::<Project>(d).map_err(|e| log::warn!("project row: {e}")).ok())
            .map(|p| {
                let dir = self.project_dir(&p.id);
                summarize(&p, dir)
            })
            .collect();
        out.sort_by(|a, b| b.modified.cmp(&a.modified));
        out
    }

    /// A name like 「未命名宣传片 3」 that is not taken yet.
    pub fn next_untitled_name(&self) -> String {
        let taken: Vec<String> = self.list_projects().into_iter().map(|p| p.name).collect();
        (1..).map(|n| format!("未命名宣传片 {n}")).find(|n| !taken.contains(n)).unwrap()
    }

    /// Move one of the folders to `to` (an empty or new folder): its files move along (a rename on the same
    /// drive, otherwise copied then removed), and every path stored in aicut.db and library.db that pointed
    /// into the old folder is rewritten. Blocking.
    pub fn move_location(&mut self, loc: Location, to: &Path) -> Result<()> {
        let from = self.dir(loc).to_path_buf();
        if to == from {
            return Ok(());
        }
        if to.starts_with(&from) {
            bail!("新位置不能在原来的文件夹里面");
        }
        if to.is_dir() && fs::read_dir(to)?.next().is_some() {
            bail!("请选一个空文件夹（新位置里已经有文件）：{}", to.display());
        }
        if from.is_dir() {
            if to.is_dir() {
                fs::remove_dir(to).ok(); // empty: let rename create it
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::rename(&from, to).is_err() {
                // another drive: copy, then remove the old folder
                copy_dir(&from, to).with_context(|| format!("复制到 {} 失败", to.display()))?;
                fs::remove_dir_all(&from).ok();
            }
        } else {
            fs::create_dir_all(to)?;
        }
        // stored paths follow (JSON text: the folder as it appears inside a JSON string)
        let (old_s, new_s) = (json_path(&from), json_path(to));
        {
            let db = self.db.lock().unwrap();
            db.execute("update projects set data = replace(data, ?1, ?2)", params![old_s, new_s])?;
            db.execute("update kv set value = replace(value, ?1, ?2) where key = 'settings'", params![old_s, new_s])?;
        }
        let lib_db = if loc == Location::Library { to.join("library.db") } else { self.library_dir.join("library.db") };
        if lib_db.is_file() {
            let c = Connection::open(&lib_db)?;
            c.execute("update items set data = replace(data, ?1, ?2)", params![old_s, new_s])?;
        }
        self.set_kv(loc.key(), &to.to_string_lossy())?;
        *self.dir_mut(loc) = to.to_path_buf();
        Ok(())
    }
}

/// A folder path as it appears inside a JSON string (backslashes escaped), for rewriting stored paths.
fn json_path(p: &Path) -> String {
    let s = serde_json::to_string(&p.to_string_lossy()).unwrap_or_default();
    s.trim_matches('"').to_string()
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            fs::copy(e.path(), &target)?;
        }
    }
    Ok(())
}

pub fn summarize(p: &Project, dir: PathBuf) -> ProjectSummary {
    let cover = p.assets.iter().find_map(|a| a.poster.clone());
    ProjectSummary {
        id: p.id.clone(),
        libs: p.assets.iter().filter_map(|a| a.lib.clone()).collect(),
        name: p.name.clone(),
        dir,
        modified: p.modified,
        cover,
        asset_count: p.assets.len(),
        duration: p.timeline.duration(),
        aspect: if p.brief.aspect == Aspect::Portrait { Aspect::Portrait } else { p.brief.aspect },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_settings_files_get_the_new_defaults() {
        let old = r#"{"theme": "light", "export_dir": null, "backup_to_cloud": true, "api": {"base_url": "https://x", "token": "t"}}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.library, LibrarySettings::default());
        assert_eq!(s.export, ExportDefaults::default());
        assert!(!s.library.auto_analyze && s.library.downloads == 3);
        let mut s2 = s.clone();
        s2.export.resolution = crate::core::render::Resolution::P2160;
        s2.library.copy_local = true;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s2).unwrap()).unwrap();
        assert_eq!((back.export.resolution, back.library.copy_local), (crate::core::render::Resolution::P2160, true));
    }

    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::at(d.path().join("Projects"), d.path().join("cache"), d.path().join("settings.json"));
        (d, s)
    }

    #[test]
    fn create_list_rename_delete() {
        let (_d, s) = store();
        assert!(s.list_projects().is_empty());
        assert_eq!(s.next_untitled_name(), "未命名宣传片 1");
        let mut a = s.create_project("未命名宣传片 1").unwrap();
        let b = s.create_project("RIDGE 手摇磨豆机").unwrap();
        assert_eq!(s.next_untitled_name(), "未命名宣传片 2");
        a.name = "RIDGE 随行咖啡套装".into();
        a.modified = Local::now();
        s.save_project(&a).unwrap();
        let list = s.list_projects();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "RIDGE 随行咖啡套装", "most recently modified first");
        s.delete_project(&b.id).unwrap();
        assert_eq!(s.list_projects().len(), 1);
        assert_eq!(s.load_project(&a.id).unwrap().name, "RIDGE 随行咖啡套装");
    }

    #[test]
    fn settings_roundtrip_and_defaults() {
        let (_d, s) = store();
        let mut st = s.load_settings();
        assert_eq!(st.theme, "dark");
        assert_eq!(st.backup_to_cloud, None);
        st.theme = "light".into();
        st.backup_to_cloud = Some(true);
        st.api.base_url = "https://api.example.com".into();
        s.save_settings(&st).unwrap();
        let back = s.load_settings();
        assert_eq!(back.theme, "light");
        assert_eq!(back.backup_to_cloud, Some(true));
        assert_eq!(back.api.base_url, "https://api.example.com");
    }

    /// settings.json and project.json files from older versions are imported into aicut.db once.
    #[test]
    fn old_files_are_imported() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("settings.json"), r#"{"theme":"light","export_dir":null,"backup_to_cloud":null}"#).unwrap();
        let elsewhere = d.path().join("elsewhere");
        let old = Store::at(elsewhere.join("Projects"), elsewhere.join("cache"), elsewhere.join("x.json")).create_project("旧项目").unwrap();
        let pdir = d.path().join("Projects").join(&old.id);
        std::fs::create_dir_all(&pdir).unwrap();
        std::fs::write(pdir.join("project.json"), serde_json::to_vec(&old).unwrap()).unwrap();
        let s = Store::at(d.path().join("Projects"), d.path().join("cache"), d.path().join("settings.json"));
        assert_eq!(s.load_settings().theme, "light");
        assert_eq!(s.load_settings().api, ApiSettings::default(), "an older file without \"api\" still loads");
        assert_eq!(s.list_projects().len(), 1);
        assert_eq!(s.load_project(&old.id).unwrap().name, "旧项目");
        assert!(d.path().join("settings.json.imported").exists() && pdir.join("project.json.imported").exists());
    }

    /// Moving the projects folder moves its files and rewrites the paths stored in the projects.
    #[test]
    fn move_a_location() {
        let (d, mut s) = store();
        let mut p = s.create_project("搬家").unwrap();
        let voice = s.project_dir(&p.id).join("voice.wav");
        std::fs::write(&voice, b"RIFF").unwrap();
        p.timeline.voice.push(crate::core::model::VoiceLine { id: "v".into(), start: 0., text: "说".into(), duration: 1., audio: Some(voice.clone()), by_ai: false });
        s.save_project(&p).unwrap();
        let to = d.path().join("别处").join("项目");
        s.move_location(Location::Projects, &to).unwrap();
        assert_eq!(s.projects_dir, to);
        let moved = to.join(&p.id).join("voice.wav");
        assert!(moved.is_file() && !voice.exists());
        assert_eq!(s.load_project(&p.id).unwrap().timeline.voice[0].audio.as_deref(), Some(moved.as_path()));
        // the choice survives a restart, and a non-empty folder is refused
        let again = Store::at(d.path().join("Projects"), d.path().join("cache"), d.path().join("settings.json"));
        assert_eq!(again.projects_dir, to);
        std::fs::create_dir_all(d.path().join("满的")).unwrap();
        std::fs::write(d.path().join("满的").join("x"), b"x").unwrap();
        assert!(s.move_location(Location::Projects, &d.path().join("满的")).is_err());
    }
}
