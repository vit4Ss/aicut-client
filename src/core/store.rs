//! Where things live, and loading/saving projects and settings.
//!
//! A project is a folder the user picks, like a Photoshop document: <folder>/<name>.aicut is the project file
//! (SQLite: the project's data, and the folder it was saved in, so a moved or renamed folder still finds its own
//! files), and what the project makes (配音, AI 补镜, exports) goes next to it.
//! Local data:   <AppData>/AICut/aicut.db (SQLite) — settings, and the projects this computer knows (id → file)
//! New projects: <Documents>/AICut/Projects by default (设置 · 新项目默认位置)
//! Library:      <Documents>/AICut/素材库/library.db (+ downloaded files)
//! Cache:        <LocalAppData>/AICut/cache/<asset id>/…  (posters, filmstrips, segment thumbs)
//! The library and cache folders can be moved in 设置 (`move_location`); paths stored in the databases follow.
//! The installer can preset the folders and a few settings (install.ini, read once).
//! Older versions kept settings.json and Projects/<id>/project.json, then (0.12.54) projects inside aicut.db:
//! both become project folders once.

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
    /// Where new projects go unless the user picks another place (each project is its own folder).
    pub projects_dir: PathBuf,
    /// 素材库 (library.db + downloads): next to the projects folder, 文档\AICut\素材库 by default.
    pub library_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// aicut.db: settings and the list of projects.
    #[allow(dead_code)]
    pub db_path: PathBuf,
    db: Arc<Mutex<Connection>>,
}

/// The extension of project files.
pub const PROJECT_EXT: &str = "aicut";

/// A folder 设置 can move (the projects one only sets where new projects go).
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
    /// 界面语言 (设置 · 常规).
    #[serde(default)]
    pub language: crate::i18n::Lang,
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
    #[serde(default)]
    pub ui: UiSettings,
}

/// How the window is arranged: the 首页 side bar, and each workflow page's panels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// 首页 side bar folded to icons.
    pub sidebar_folded: bool,
    /// 首页 side bar width when open, dragged by its edge (none: the default).
    pub sidebar_w: Option<f32>,
    /// Panel layouts by page ("assets", "reference", "editor"); a page not listed uses its default.
    pub layouts: std::collections::BTreeMap<String, super::layout::Layout>,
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
        Self { theme: "dark".into(), language: Default::default(), export_dir: None, backup_to_cloud: None, api: ApiSettings::default(), library: LibrarySettings::default(), export: ExportDefaults::default(), update: UpdateSettings::default(), ui: UiSettings::default() }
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
                     create table if not exists projects (id text primary key, name text not null, modified text not null, data text not null);
                     create table if not exists project_files (id text primary key, file text not null, name text not null, touched text not null, summary text not null);",
                )?;
                Ok(c)
            })
            .unwrap_or_else(|e| {
                log::error!("aicut.db: {e} — keeping data in memory this time");
                let c = Connection::open_in_memory().expect("in-memory database");
                c.execute_batch(
                    "create table kv (key text primary key, value text not null);
                     create table projects (id text primary key, name text not null, modified text not null, data text not null);
                     create table project_files (id text primary key, file text not null, name text not null, touched text not null, summary text not null);",
                )
                .ok();
                c
            });
        let mut st = Self { projects_dir, library_dir, cache_dir, db_path, db: Arc::new(Mutex::new(conn)) };
        st.apply_install_choices(&data_dir.join("install.ini"));
        // folders chosen in the installer or moved in 设置
        for loc in [Location::Projects, Location::Library, Location::Cache] {
            if let Some(p) = st.kv(loc.key()) {
                *st.dir_mut(loc) = PathBuf::from(p);
            }
        }
        st.import_old_files(&data_dir.join("settings.json"));
        st.projects_to_folders();
        st
    }

    /// What the user picked in the installer (folders, 外观, 自动更新), written to install.ini next to aicut.db.
    /// Applied once (the file is renamed install.ini.applied); folders already in use are not changed.
    fn apply_install_choices(&self, ini: &Path) {
        let Ok(text) = fs::read_to_string(ini) else { return };
        let text = text.trim_start_matches('\u{feff}');
        let get = |key: &str| {
            text.lines().find_map(|l| {
                let (k, v) = l.split_once('=')?;
                (k.trim() == key).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
            })
        };
        for (loc, key) in [(Location::Projects, "projects"), (Location::Library, "library"), (Location::Cache, "cache")] {
            if let Some(dir) = get(key) {
                if self.kv(loc.key()).is_none() && fs::create_dir_all(&dir).is_ok() {
                    self.set_kv(loc.key(), &dir).ok();
                }
            }
        }
        let mut st = self.load_settings();
        if let Some(theme) = get("theme").filter(|t| ["system", "dark", "light"].contains(&t.as_str())) {
            st.theme = theme;
        }
        if let Some(a) = get("auto_update") {
            st.update.auto = a == "1";
        }
        self.save_settings(&st).ok();
        fs::rename(ini, ini.with_extension("ini.applied")).ok();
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
                        if self.save_legacy_row(&p).is_ok() {
                            fs::rename(&file, file.with_extension("json.imported")).ok();
                        }
                    }
                    Err(err) => log::warn!("old project {}: {err}", file.display()),
                }
            }
        }
        self.set_kv("imported_files", "1").ok();
    }

    /// Older project files go into the 0.12.54 table first; `projects_to_folders` turns them into folders.
    fn save_legacy_row(&self, p: &Project) -> Result<()> {
        let data = serde_json::to_string(p)?;
        let db = self.db.lock().unwrap();
        db.execute(
            "insert into projects (id, name, modified, data) values (?1, ?2, ?3, ?4)
             on conflict (id) do update set name = excluded.name, modified = excluded.modified, data = excluded.data",
            params![p.id, p.name, p.modified.to_rfc3339(), data],
        )?;
        Ok(())
    }

    /// Where exports go when no project is open and no export folder was chosen.
    pub fn default_export_dir(&self) -> PathBuf {
        self.projects_dir.parent().map(|p| p.join("导出")).unwrap_or_else(|| self.projects_dir.join("导出"))
    }

    /// The project's folder (where its .aicut file is).
    pub fn project_dir(&self, id: &str) -> PathBuf {
        self.project_file(id).and_then(|f| f.parent().map(Path::to_path_buf)).unwrap_or_else(|| self.projects_dir.join(id))
    }

    /// The project's .aicut file, if this computer knows the project.
    pub fn project_file(&self, id: &str) -> Option<PathBuf> {
        let db = self.db.lock().unwrap();
        db.query_row("select file from project_files where id = ?1", [id], |r| r.get::<_, String>(0)).optional().ok().flatten().map(PathBuf::from)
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

    /// A new project in the default place (`projects_dir`).
    pub fn create_project(&self, name: &str) -> Result<Project> {
        self.create_project_in(name, &self.projects_dir.clone())
    }

    /// A new project: the folder `parent`/`name` (new, or empty) with `name`.aicut in it.
    pub fn create_project_in(&self, name: &str, parent: &Path) -> Result<Project> {
        let name = valid_name(name)?;
        let folder = parent.join(&name);
        if folder.is_file() || (folder.is_dir() && fs::read_dir(&folder)?.next().is_some()) {
            bail!(t!("{parent} 里已经有「{name}」了，换个名字或位置", parent = parent.display(), name = name));
        }
        fs::create_dir_all(&folder).with_context(|| t!("创建项目文件夹失败：{path}", path = folder.display()))?;
        let now = Local::now();
        let p = Project {
            version: PROJECT_VERSION,
            id: new_id("p"),
            name: name.clone(),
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
        let file = folder.join(format!("{name}.{PROJECT_EXT}"));
        write_project_file(&file, &p)?;
        self.register(&p, &file)?;
        Ok(p)
    }

    /// Remember where a project's file is (and a summary for the project lists).
    fn register(&self, p: &Project, file: &Path) -> Result<()> {
        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let summary = serde_json::to_string(&summarize(p, dir))?;
        let db = self.db.lock().unwrap();
        db.execute(
            "insert into project_files (id, file, name, touched, summary) values (?1, ?2, ?3, ?4, ?5)
             on conflict (id) do update set file = excluded.file, name = excluded.name, touched = excluded.touched, summary = excluded.summary",
            params![p.id, file.to_string_lossy(), p.name, Local::now().to_rfc3339(), summary],
        )
        .context(t!("保存项目列表失败"))?;
        Ok(())
    }

    pub fn save_project(&self, p: &Project) -> Result<()> {
        let file = self.project_file(&p.id).with_context(|| t!("「{name}」不在项目列表里", name = p.name))?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).with_context(|| t!("项目文件夹不见了，也没法重新创建：{path}", path = dir.display()))?;
        }
        write_project_file(&file, p)?;
        self.register(p, &file)
    }

    pub fn load_project(&self, id: &str) -> Result<Project> {
        let file = self.project_file(id).with_context(|| t!("没有这个项目：{id}", id = id))?;
        read_project_file(&file)
    }

    /// Open a project folder (or its .aicut file) from anywhere and add it to the list. A copy of a project
    /// this computer already knows (same id, the original still there) becomes a project of its own.
    pub fn open_project_path(&self, path: &Path) -> Result<Project> {
        let file = find_project_file(path)?;
        let mut p = read_project_file(&file)?;
        if let Some(known) = self.project_file(&p.id) {
            if !same_file(&known, &file) && known.is_file() {
                p.id = new_id("p");
                write_project_file(&file, &p)?;
            }
        }
        self.register(&p, &file)?;
        Ok(p)
    }

    /// Drop a project from the list; with `delete_files` its folder goes to the Recycle Bin too (only a folder
    /// named after the project file, i.e. one AICut made; otherwise just the .aicut file).
    pub fn remove_project(&self, id: &str, delete_files: bool) -> Result<()> {
        if delete_files {
            if let Some(file) = self.project_file(id) {
                let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
                let own_folder = folder.file_name().is_some() && folder.file_name() == file.file_stem() && folder != self.projects_dir;
                let target = if own_folder { folder } else { file };
                if target.exists() {
                    trash::delete(&target).with_context(|| t!("没能把 {path} 移到回收站", path = target.display()))?;
                }
            }
        }
        let db = self.db.lock().unwrap();
        db.execute("delete from project_files where id = ?1", [id])?;
        Ok(())
    }

    /// Give a project a new name. A folder and file named after the old name are renamed too (when nothing
    /// holds them); paths inside the folder follow. Returns the project as saved.
    pub fn rename_project(&self, id: &str, name: &str) -> Result<Project> {
        let name = valid_name(name)?;
        let file = self.project_file(id).with_context(|| t!("没有这个项目：{id}", id = id))?;
        let mut p = read_project_file(&file)?;
        p.name = name.clone();
        p.modified = Local::now();
        let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut new_file = file.clone();
        if folder.file_name().is_some() && folder.file_name() == file.file_stem() {
            let new_folder = folder.with_file_name(&name);
            if !new_folder.exists() && fs::rename(&folder, &new_folder).is_ok() {
                let moved = new_folder.join(file.file_name().unwrap_or_default());
                let named = new_folder.join(format!("{name}.{PROJECT_EXT}"));
                new_file = if fs::rename(&moved, &named).is_ok() { named } else { moved };
                p = serde_json::from_str(&rewrite_root(&serde_json::to_string(&p)?, &folder, &new_folder))?;
            }
        }
        write_project_file(&new_file, &p)?;
        self.register(&p, &new_file)?;
        Ok(p)
    }

    /// The projects this computer knows, most recently used first. A project whose file is gone (moved,
    /// deleted, on a drive that is not plugged in) is listed with `missing`.
    pub fn list_projects(&self) -> Vec<ProjectSummary> {
        let rows: Vec<(String, String)> = {
            let db = self.db.lock().unwrap();
            let Ok(mut stmt) = db.prepare("select file, summary from project_files order by touched desc") else { return Vec::new() };
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|it| it.flatten().collect()).unwrap_or_default()
        };
        rows.into_iter()
            .filter_map(|(file, summary)| {
                let mut s: ProjectSummary = serde_json::from_str(&summary).map_err(|e| log::warn!("project summary: {e}")).ok()?;
                s.file = PathBuf::from(file);
                s.dir = s.file.parent().map(Path::to_path_buf).unwrap_or_default();
                s.missing = !s.file.is_file();
                Some(s)
            })
            .collect()
    }

    /// A name like 「未命名宣传片 3」 that is not taken yet (in the list or as a folder in `parent`).
    pub fn next_untitled_name(&self) -> String {
        self.next_untitled_name_in(&self.projects_dir.clone())
    }

    pub fn next_untitled_name_in(&self, parent: &Path) -> String {
        let taken: Vec<String> = self.list_projects().into_iter().map(|p| p.name).collect();
        (1..).map(|n| format!("未命名宣传片 {n}")).find(|n| !taken.contains(n) && !parent.join(n).exists()).unwrap()
    }

    /// Where new projects go (设置 · 新项目默认位置, and the last place picked when creating one).
    pub fn set_projects_dir(&mut self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir).with_context(|| t!("创建文件夹失败：{path}", path = dir.display()))?;
        self.set_kv(Location::Projects.key(), &dir.to_string_lossy())?;
        self.projects_dir = dir.to_path_buf();
        Ok(())
    }

    /// Projects kept inside aicut.db (0.12.54) or imported from project.json files become project folders in
    /// `projects_dir`; the files they had in Projects/<id> move into the new folder.
    fn projects_to_folders(&self) {
        let rows: Vec<(String, String)> = {
            let db = self.db.lock().unwrap();
            let Ok(mut stmt) = db.prepare("select id, data from projects") else { return };
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|it| it.flatten().collect()).unwrap_or_default()
        };
        for (id, data) in rows {
            let r = (|| -> Result<()> {
                let p: Project = serde_json::from_str(&data)?;
                let name = clean_name(&p.name);
                let folder = (1..).map(|n| if n == 1 { name.clone() } else { format!("{name} {n}") }).map(|n| self.projects_dir.join(n)).find(|f| !f.exists()).unwrap();
                let old_dir = self.projects_dir.join(&id);
                let mut data = data.clone();
                if old_dir.is_dir() && fs::rename(&old_dir, &folder).is_ok() {
                    data = rewrite_root(&data, &old_dir, &folder);
                } else {
                    fs::create_dir_all(&folder)?;
                }
                let p: Project = serde_json::from_str(&data)?;
                let file = folder.join(format!("{}.{PROJECT_EXT}", folder.file_name().unwrap_or_default().to_string_lossy()));
                write_project_file(&file, &p)?;
                self.register(&p, &file)?;
                let db = self.db.lock().unwrap();
                db.execute("delete from projects where id = ?1", [&id])?;
                Ok(())
            })();
            if let Err(e) = r {
                log::warn!("project {id} → folder: {e:#}");
            }
        }
    }

    /// Move one of the folders to `to` (an empty or new folder): its files move along (a rename on the same
    /// drive, otherwise copied then removed), and every path stored in aicut.db and library.db that pointed
    /// into the old folder is rewritten. Blocking.
    pub fn move_location(&mut self, loc: Location, to: &Path) -> Result<()> {
        if loc == Location::Projects {
            // projects are folders of their own: this only changes where new ones go
            return self.set_projects_dir(to);
        }
        let from = self.dir(loc).to_path_buf();
        if to == from {
            return Ok(());
        }
        if to.starts_with(&from) {
            bail!(t!("新位置不能在原来的文件夹里面"));
        }
        if to.is_dir() && fs::read_dir(to)?.next().is_some() {
            bail!(t!("请选一个空文件夹（新位置里已经有文件）：{path}", path = to.display()));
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
                copy_dir(&from, to).with_context(|| t!("复制到 {path} 失败", path = to.display()))?;
                fs::remove_dir_all(&from).ok();
            }
        } else {
            fs::create_dir_all(to)?;
        }
        // stored paths follow (JSON text: the folder as it appears inside a JSON string)
        let (old_s, new_s) = (json_path(&from), json_path(to));
        {
            let db = self.db.lock().unwrap();
            db.execute("update kv set value = replace(value, ?1, ?2) where key = 'settings'", params![old_s, new_s])?;
            db.execute("update project_files set summary = replace(summary, ?1, ?2)", params![old_s, new_s])?;
        }
        for s in self.list_projects().into_iter().filter(|s| !s.missing) {
            if let Err(e) = Connection::open(&s.file).and_then(|c| c.execute("update project set value = replace(value, ?1, ?2) where key = 'data'", params![old_s, new_s])) {
                log::warn!("{}: {e}", s.file.display());
            }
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

/// Paths under `from` in a project's JSON pointed at `to` instead (a moved or renamed project folder).
fn rewrite_root(data: &str, from: &Path, to: &Path) -> String {
    let (f, t) = (json_path(from), json_path(to));
    let sep = json_path(Path::new(std::path::MAIN_SEPARATOR_STR));
    data.replace(&format!("{f}{sep}"), &format!("{t}{sep}")).replace(&format!("\"{f}\""), &format!("\"{t}\""))
}

/// Characters Windows does not allow in file names.
const BAD_CHARS: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// A project name that can also be a folder name, or why not.
pub fn valid_name(name: &str) -> Result<String> {
    let n = name.trim().trim_end_matches('.').trim().to_string();
    if n.is_empty() {
        bail!(t!("项目名称不能为空"));
    }
    if n.contains(BAD_CHARS) || n.chars().any(char::is_control) {
        bail!(t!("项目名称里不能有 \\ / : * ? \" < > | 这些字符"));
    }
    if n.chars().count() > 80 {
        bail!(t!("项目名称太长了（最多 80 个字）"));
    }
    Ok(n)
}

/// `name` made into a usable folder name (for older projects).
fn clean_name(name: &str) -> String {
    let n: String = name.chars().map(|c| if BAD_CHARS.contains(&c) || c.is_control() { '_' } else { c }).take(80).collect();
    let n = n.trim().trim_end_matches('.').trim().to_string();
    if n.is_empty() { "未命名宣传片".into() } else { n }
}

/// Saves a project file: a small SQLite database (key → value) with the project's JSON (`data`) and the folder
/// it was saved in (`root`).
pub fn write_project_file(file: &Path, p: &Project) -> Result<()> {
    let folder = file.parent().unwrap_or(Path::new("."));
    let data = serde_json::to_string(p)?;
    let c = Connection::open(file).with_context(|| t!("打不开项目文件：{path}", path = file.display()))?;
    // no WAL: project folders get copied around, sometimes onto network drives
    c.execute_batch("pragma journal_mode = delete; create table if not exists project (key text primary key, value text not null);")
        .with_context(|| t!("写不了项目文件：{path}", path = file.display()))?;
    let tx = c.unchecked_transaction()?;
    let root = folder.to_string_lossy().to_string();
    for (k, v) in [("data", data.as_str()), ("root", root.as_str()), ("format", "1"), ("app", crate::core::update::current())] {
        tx.execute("insert into project (key, value) values (?1, ?2) on conflict (key) do update set value = excluded.value", params![k, v])?;
    }
    tx.commit().with_context(|| t!("保存项目失败：{path}", path = file.display()))?;
    Ok(())
}

/// Reads a project file. When the folder was moved or renamed since it was saved, paths into it follow.
pub fn read_project_file(file: &Path) -> Result<Project> {
    if !file.is_file() {
        bail!(t!("找不到项目文件：{path}", path = file.display()));
    }
    let c = Connection::open(file).with_context(|| t!("打不开项目文件：{path}", path = file.display()))?;
    let get = |k: &str| c.query_row("select value from project where key = ?1", [k], |r| r.get::<_, String>(0)).optional();
    let mut data = get("data").ok().flatten().with_context(|| t!("不是 AICut 项目文件：{path}", path = file.display()))?;
    let folder = file.parent().unwrap_or(Path::new("."));
    if let Some(root) = get("root").ok().flatten().map(PathBuf::from) {
        if root != folder {
            data = rewrite_root(&data, &root, folder);
        }
    }
    serde_json::from_str(&data).with_context(|| t!("项目文件损坏：{path}", path = file.display()))
}

/// The project file for a picked path: the .aicut file itself, or the (newest) one in a folder.
pub fn find_project_file(path: &Path) -> Result<PathBuf> {
    let is_project = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXT));
    if path.is_file() {
        if is_project(path) {
            return Ok(path.to_path_buf());
        }
        bail!(t!("这不是 AICut 项目文件（.aicut）：{path}", path = path.display()));
    }
    let mut found: Vec<PathBuf> = fs::read_dir(path)
        .with_context(|| t!("打不开文件夹：{path}", path = path.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_project(p))
        .collect();
    found.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    found.pop().with_context(|| t!("这个文件夹里没有 AICut 项目（.aicut 文件）：{path}", path = path.display()))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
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
        file: PathBuf::new(),
        missing: false,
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
        let a = s.create_project("未命名宣传片 1").unwrap();
        let b = s.create_project("RIDGE 手摇磨豆机").unwrap();
        assert_eq!(s.next_untitled_name(), "未命名宣传片 2");
        assert!(s.projects_dir.join("RIDGE 手摇磨豆机").join("RIDGE 手摇磨豆机.aicut").is_file(), "a folder per project, with its .aicut file");
        let a = s.rename_project(&a.id, "RIDGE 随行咖啡套装").unwrap();
        assert_eq!(a.name, "RIDGE 随行咖啡套装");
        assert!(s.projects_dir.join("RIDGE 随行咖啡套装").join("RIDGE 随行咖啡套装.aicut").is_file(), "folder and file follow the name");
        assert!(!s.projects_dir.join("未命名宣传片 1").exists());
        let list = s.list_projects();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "RIDGE 随行咖啡套装", "most recently used first");
        assert!(s.create_project("RIDGE 随行咖啡套装").is_err(), "a folder that is already there is not reused");
        assert!(s.create_project("a/b").is_err() && s.create_project("  ").is_err());
        s.remove_project(&b.id, false).unwrap();
        assert_eq!(s.list_projects().len(), 1);
        assert!(s.projects_dir.join("RIDGE 手摇磨豆机").exists(), "only taken off the list");
        assert_eq!(s.load_project(&a.id).unwrap().name, "RIDGE 随行咖啡套装");
    }

    /// A project folder anywhere: opened by path, moved (its own paths follow), copied (becomes its own project),
    /// gone (listed as missing).
    #[test]
    fn project_folders_travel() {
        let (d, s) = store();
        let mut p = s.create_project_in("露营", &d.path().join("D盘")).unwrap();
        let folder = s.project_dir(&p.id);
        assert_eq!(folder, d.path().join("D盘").join("露营"));
        let voice = folder.join("voice").join("1.wav");
        std::fs::create_dir_all(voice.parent().unwrap()).unwrap();
        std::fs::write(&voice, b"RIFF").unwrap();
        p.timeline.voice.push(crate::core::model::VoiceLine { id: "v".into(), start: 0., text: "说".into(), duration: 1., audio: Some(voice.clone()), by_ai: false });
        s.save_project(&p).unwrap();
        // the user moves the folder: it shows as missing until opened again from its new place
        let moved = d.path().join("移动硬盘").join("露营");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&folder, &moved).unwrap();
        assert!(s.list_projects()[0].missing);
        let back = s.open_project_path(&moved).unwrap();
        assert_eq!(back.id, p.id, "same project, new place");
        assert_eq!(back.timeline.voice[0].audio.as_deref(), Some(moved.join("voice").join("1.wav").as_path()), "paths into the folder follow it");
        assert!(!s.list_projects()[0].missing);
        // a copy of the folder next to it is a project of its own
        let copy = d.path().join("移动硬盘").join("露营 副本");
        copy_dir(&moved, &copy).unwrap();
        let c = s.open_project_path(&copy.join("露营.aicut")).unwrap();
        assert_ne!(c.id, p.id);
        assert_eq!(c.timeline.voice[0].audio.as_deref(), Some(copy.join("voice").join("1.wav").as_path()));
        assert_eq!(s.list_projects().len(), 2);
        assert!(s.open_project_path(d.path()).is_err(), "a folder without a project");
    }

    /// Projects from 0.12.54 (inside aicut.db) become folders; their Projects/<id> files move along.
    #[test]
    fn database_projects_become_folders() {
        let d = tempfile::tempdir().unwrap();
        let elsewhere = d.path().join("elsewhere");
        let mut old = Store::at(elsewhere.join("Projects"), elsewhere.join("cache"), elsewhere.join("x.json")).create_project("旧:项目").unwrap_or_else(|_| {
            Store::at(elsewhere.join("Projects"), elsewhere.join("cache"), elsewhere.join("x.json")).create_project("旧项目").unwrap()
        });
        old.name = "旧:项目".into();
        let projects = d.path().join("Projects");
        let old_dir = projects.join(&old.id);
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(old_dir.join("v.wav"), b"RIFF").unwrap();
        old.timeline.voice.push(crate::core::model::VoiceLine { id: "v".into(), start: 0., text: "说".into(), duration: 1., audio: Some(old_dir.join("v.wav")), by_ai: false });
        {
            let c = Connection::open(d.path().join("aicut.db")).unwrap();
            c.execute_batch("create table projects (id text primary key, name text not null, modified text not null, data text not null);").unwrap();
            c.execute("insert into projects values (?1, ?2, ?3, ?4)", params![old.id, old.name, old.modified.to_rfc3339(), serde_json::to_string(&old).unwrap()]).unwrap();
        }
        let s = Store::at(projects.clone(), d.path().join("cache"), d.path().join("settings.json"));
        let list = s.list_projects();
        assert_eq!(list.len(), 1);
        let folder = projects.join("旧_项目");
        assert_eq!(list[0].dir, folder);
        let p = s.load_project(&old.id).unwrap();
        assert_eq!(p.name, "旧:项目");
        assert_eq!(p.timeline.voice[0].audio.as_deref(), Some(folder.join("v.wav").as_path()));
        assert!(folder.join("v.wav").is_file() && !old_dir.exists());
    }

    /// The installer's choices are taken once; folders already in use stay.
    #[test]
    fn install_choices() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("我的素材");
        std::fs::write(d.path().join("install.ini"), format!("{}projects={}\r\nlibrary={}\r\ncache=\r\ntheme=light\r\nauto_update=0\r\n", "\u{feff}", d.path().join("项目").display(), lib.display())).unwrap();
        let s = Store::at(d.path().join("Projects"), d.path().join("cache"), d.path().join("settings.json"));
        assert_eq!((s.projects_dir.clone(), s.library_dir.clone(), s.cache_dir.clone()), (d.path().join("项目"), lib.clone(), d.path().join("cache")));
        assert!(lib.is_dir());
        let st = s.load_settings();
        assert_eq!((st.theme.as_str(), st.update.auto), ("light", false));
        assert!(d.path().join("install.ini.applied").exists() && !d.path().join("install.ini").exists());
        // a second install.ini (reinstall over a used AICut) does not move folders
        std::fs::write(d.path().join("install.ini"), format!("library={}\n", d.path().join("别处").display())).unwrap();
        let again = Store::at(d.path().join("Projects"), d.path().join("cache"), d.path().join("settings.json"));
        assert_eq!(again.library_dir, lib);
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
        let folder = d.path().join("Projects").join("旧项目");
        assert!(d.path().join("settings.json.imported").exists() && folder.join("project.json.imported").exists() && folder.join("旧项目.aicut").is_file());
    }

    /// Moving the cache folder moves its files and rewrites the paths stored in the projects; the projects
    /// "location" only says where new ones go.
    #[test]
    fn move_a_location() {
        let (d, mut s) = store();
        let mut p = s.create_project("搬家").unwrap();
        let poster = s.asset_cache("a1").join("poster.jpg");
        std::fs::create_dir_all(poster.parent().unwrap()).unwrap();
        std::fs::write(&poster, b"jpg").unwrap();
        p.timeline.voice.push(crate::core::model::VoiceLine { id: "v".into(), start: 0., text: "说".into(), duration: 1., audio: Some(poster.clone()), by_ai: false });
        s.save_project(&p).unwrap();
        let to = d.path().join("别处").join("缓存");
        s.move_location(Location::Cache, &to).unwrap();
        assert_eq!(s.cache_dir, to);
        let moved = to.join("a1").join("poster.jpg");
        assert!(moved.is_file() && !poster.exists());
        assert_eq!(s.load_project(&p.id).unwrap().timeline.voice[0].audio.as_deref(), Some(moved.as_path()));
        // the choice survives a restart, and a non-empty folder is refused
        let again = Store::at(d.path().join("Projects"), d.path().join("cache"), d.path().join("settings.json"));
        assert_eq!(again.cache_dir, to);
        std::fs::create_dir_all(d.path().join("满的")).unwrap();
        std::fs::write(d.path().join("满的").join("x"), b"x").unwrap();
        assert!(s.move_location(Location::Cache, &d.path().join("满的")).is_err());
        // projects: only the default place for new ones changes, existing ones stay where they are
        let old_folder = s.project_dir(&p.id);
        s.move_location(Location::Projects, &d.path().join("满的")).unwrap();
        assert_eq!(s.projects_dir, d.path().join("满的"));
        assert_eq!(s.project_dir(&p.id), old_folder);
        assert_eq!(s.create_project("新的").map(|n| s.project_dir(&n.id)).unwrap(), d.path().join("满的").join("新的"));
    }
}
