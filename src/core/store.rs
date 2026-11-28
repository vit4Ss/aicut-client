//! Where things live on disk, and loading/saving projects and settings.
//!
//! Projects:  <Documents>/AICut/Projects/<id>/project.json
//! Library:   <Documents>/AICut/素材库/library.db (+ downloaded files)
//! Cache:     <LocalAppData>/AICut/cache/<asset id>/…  (posters, filmstrips, segment thumbs)
//! Settings:  <AppData>/AICut/settings.json

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};

use super::model::{new_id, Aspect, Project, ProjectSummary, PROJECT_VERSION};

#[derive(Clone, Debug)]
pub struct Store {
    pub projects_dir: PathBuf,
    /// 素材库 (library.db + downloads): next to the projects folder, 文档\AICut\素材库 by default.
    pub library_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub settings_path: PathBuf,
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
    /// Standard per-user locations.
    pub fn default_locations() -> Self {
        let docs = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let local = dirs::data_local_dir().unwrap_or_else(|| docs.clone());
        let config = dirs::config_dir().unwrap_or_else(|| local.clone());
        Self::at(docs.join("AICut").join("Projects"), local.join("AICut").join("cache"), config.join("AICut").join("settings.json"))
    }

    pub fn at(projects_dir: PathBuf, cache_dir: PathBuf, settings_path: PathBuf) -> Self {
        let library_dir = projects_dir.parent().map(|p| p.join("素材库")).unwrap_or_else(|| projects_dir.join("素材库"));
        Self { projects_dir, library_dir, cache_dir, settings_path }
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
        fs::read(&self.settings_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        write_json_atomic(&self.settings_path, s)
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

    pub fn save_project(&self, p: &Project) -> Result<()> {
        let dir = self.project_dir(&p.id);
        fs::create_dir_all(&dir).with_context(|| format!("创建项目目录失败：{}", dir.display()))?;
        write_json_atomic(&dir.join("project.json"), p)
    }

    pub fn load_project(&self, id: &str) -> Result<Project> {
        let path = self.project_dir(id).join("project.json");
        let bytes = fs::read(&path).with_context(|| format!("读取项目失败：{}", path.display()))?;
        serde_json::from_slice(&bytes).with_context(|| format!("项目文件损坏：{}", path.display()))
    }

    pub fn delete_project(&self, id: &str) -> Result<()> {
        let dir = self.project_dir(id);
        if dir.join("project.json").exists() {
            fs::remove_dir_all(&dir).with_context(|| format!("删除项目失败：{}", dir.display()))?;
        }
        Ok(())
    }

    /// All projects, most recently modified first. Unreadable folders are skipped.
    pub fn list_projects(&self) -> Vec<ProjectSummary> {
        let Ok(entries) = fs::read_dir(&self.projects_dir) else { return Vec::new() };
        let mut out: Vec<ProjectSummary> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let id = e.file_name().to_string_lossy().to_string();
                let p = self.load_project(&id).ok()?;
                Some(summarize(&p, e.path()))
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

/// Write to a temp file then rename, so a crash never leaves half a project.json.
fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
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
        // settings written by an older version (no "api" key) still load
        std::fs::write(&s.settings_path, r#"{"theme":"light","export_dir":null,"backup_to_cloud":null}"#).unwrap();
        assert_eq!(s.load_settings().api, ApiSettings::default());
    }
}
