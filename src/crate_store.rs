//! Domain model and JSON persistence for a SoundCrate **Crate**.

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

const DEFAULT_CATEGORY_ID: &str = "general";
const DEFAULT_CATEGORY_NAME: &str = "General";
const CURRENT_CRATE_VERSION: u32 = 1;

/// Unique identifier for a **Sound** within a **Crate**.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SoundId(String);

impl SoundId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SoundId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Unique identifier for a **Category** within a **Crate**.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CategoryId(String);

impl CategoryId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CategoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Errors produced when mutating or persisting a **Crate**.
#[derive(Debug, Error)]
pub enum CrateError {
    #[error("sound not found: {0}")]
    SoundNotFound(SoundId),

    #[error("category not found: {0}")]
    CategoryNotFound(CategoryId),

    #[error("cannot delete the default category")]
    CannotDeleteDefaultCategory,

    #[error("a sound with path '{0}' already exists in the crate")]
    DuplicateSoundPath(PathBuf),

    #[error("title cannot be empty")]
    EmptyTitle,

    #[error("failed to resolve application data directory")]
    NoDataDir,

    #[error("i/o error while accessing crate storage: {0}")]
    Io(#[from] std::io::Error),

    #[error("failed to parse crate file: {0}")]
    Json(#[from] serde_json::Error),
}

/// An entry in a **Crate** uniquely identified by its external audio file path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub id: SoundId,
    pub path: PathBuf,
    pub title: String,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub lufs: Option<f32>,
    #[serde(default)]
    pub hotkey: Option<String>,
    pub categories: Vec<CategoryId>,
}

impl Sound {
    /// Returns true when the referenced audio file currently exists on disk.
    #[must_use]
    pub fn exists_on_disk(&self) -> bool {
        self.path.is_file()
    }
}

/// A named, optionally nested grouping of **Sounds** inside a **Crate**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<CategoryId>,
}

/// Persisted user audio settings alongside the **Crate**.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrateSettings {
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    #[serde(default)]
    pub monitor_device: Option<String>,
}

fn default_master_volume() -> f32 {
    0.85
}

impl Default for CrateSettings {
    fn default() -> Self {
        Self {
            master_volume: default_master_volume(),
            monitor_device: None,
        }
    }
}

/// Result of attempting to add a file path to a **Crate**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddSoundOutcome {
    Added(SoundId),
    AlreadyExists(SoundId),
}

/// The persistent collection of **Sounds** and **Categories** managed by SoundCrate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Crate {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_category_id")]
    pub default_category_id: CategoryId,
    #[serde(default)]
    pub settings: CrateSettings,
    #[serde(default)]
    pub categories: Vec<Category>,
    #[serde(default)]
    pub sounds: Vec<Sound>,
    #[serde(default = "default_next_seq")]
    next_seq: u64,
}

fn default_version() -> u32 {
    CURRENT_CRATE_VERSION
}

fn default_category_id() -> CategoryId {
    CategoryId::new(DEFAULT_CATEGORY_ID)
}

fn default_next_seq() -> u64 {
    1
}

impl Default for Crate {
    fn default() -> Self {
        Self {
            version: CURRENT_CRATE_VERSION,
            default_category_id: default_category_id(),
            settings: CrateSettings::default(),
            categories: vec![Category {
                id: default_category_id(),
                name: DEFAULT_CATEGORY_NAME.to_owned(),
                parent_id: None,
            }],
            sounds: Vec::new(),
            next_seq: 1,
        }
    }
}

impl Crate {
    /// Ensures the default **Category** and non-empty **Category** invariants hold after load.
    pub fn normalize_invariants(&mut self) {
        if !self
            .categories
            .iter()
            .any(|c| c.id == self.default_category_id)
        {
            self.categories.insert(
                0,
                Category {
                    id: self.default_category_id.clone(),
                    name: DEFAULT_CATEGORY_NAME.to_owned(),
                    parent_id: None,
                },
            );
        }

        let valid_ids: HashSet<&CategoryId> = self.categories.iter().map(|c| &c.id).collect();
        for sound in &mut self.sounds {
            sound.categories.retain(|id| valid_ids.contains(id));
            if sound.categories.is_empty() {
                sound.categories.push(self.default_category_id.clone());
            }
        }
        self.settings.master_volume = self.settings.master_volume.clamp(0.0, 1.0);
    }

    fn allocate_sound_id(&mut self) -> SoundId {
        loop {
            let candidate = SoundId::new(format!("snd_{}", self.next_seq));
            self.next_seq = self.next_seq.saturating_add(1);
            if !self.sounds.iter().any(|s| s.id == candidate) {
                return candidate;
            }
        }
    }

    fn allocate_category_id(&mut self) -> CategoryId {
        loop {
            let candidate = CategoryId::new(format!("cat_{}", self.next_seq));
            self.next_seq = self.next_seq.saturating_add(1);
            if !self.categories.iter().any(|c| c.id == candidate) {
                return candidate;
            }
        }
    }

    /// Adds a **Sound** to the **Crate** (or attaches `category_id` if the path already exists).
    ///
    /// When `category_id` is `None`, the **Sound** is placed in the default **Category**.
    pub fn add_sound(
        &mut self,
        path: &Path,
        title: Option<&str>,
        duration_ms: Option<u64>,
        category_id: Option<&CategoryId>,
    ) -> Result<AddSoundOutcome, CrateError> {
        let normalized_path = normalize_path(path);
        let target_cat = match category_id {
            Some(id) => {
                if !self.categories.iter().any(|c| &c.id == id) {
                    return Err(CrateError::CategoryNotFound(id.clone()));
                }
                id.clone()
            }
            None => self.default_category_id.clone(),
        };

        if let Some(existing) = self
            .sounds
            .iter_mut()
            .find(|s| paths_match(&s.path, &normalized_path))
        {
            if !existing.categories.contains(&target_cat) {
                existing.categories.push(target_cat);
            }
            if existing.duration_ms.is_none() {
                existing.duration_ms = duration_ms;
            }
            return Ok(AddSoundOutcome::AlreadyExists(existing.id.clone()));
        }

        let resolved_title = title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| derive_title_from_path(&normalized_path));

        let id = self.allocate_sound_id();
        self.sounds.push(Sound {
            id: id.clone(),
            path: normalized_path,
            title: resolved_title,
            duration_ms,
            gain_db: 0.0,
            lufs: None,
            hotkey: None,
            categories: vec![target_cat],
        });

        Ok(AddSoundOutcome::Added(id))
    }

    /// Removes a **Sound** from the **Crate** without modifying the file on disk.
    pub fn remove_sound(&mut self, id: &SoundId) -> Result<Sound, CrateError> {
        let Some(pos) = self.sounds.iter().position(|s| &s.id == id) else {
            return Err(CrateError::SoundNotFound(id.clone()));
        };
        Ok(self.sounds.remove(pos))
    }

    /// Renames a **Sound**'s display title.
    pub fn rename_sound(&mut self, id: &SoundId, new_title: &str) -> Result<(), CrateError> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Err(CrateError::EmptyTitle);
        }
        let Some(sound) = self.sounds.iter_mut().find(|s| &s.id == id) else {
            return Err(CrateError::SoundNotFound(id.clone()));
        };
        sound.title = trimmed.to_owned();
        Ok(())
    }

    /// Updates a **Sound**'s external file path (e.g. after relocating a missing file).
    pub fn relocate_sound(
        &mut self,
        id: &SoundId,
        new_path: &Path,
        new_duration_ms: Option<u64>,
    ) -> Result<(), CrateError> {
        let normalized = normalize_path(new_path);
        if self
            .sounds
            .iter()
            .any(|s| &s.id != id && paths_match(&s.path, &normalized))
        {
            return Err(CrateError::DuplicateSoundPath(normalized));
        }

        let Some(sound) = self.sounds.iter_mut().find(|s| &s.id == id) else {
            return Err(CrateError::SoundNotFound(id.clone()));
        };
        sound.path = normalized;
        if new_duration_ms.is_some() {
            sound.duration_ms = new_duration_ms;
        }
        Ok(())
    }

    /// Creates a new **Category**, optionally nested under `parent_id`.
    pub fn create_category(
        &mut self,
        name: &str,
        parent_id: Option<&CategoryId>,
    ) -> Result<CategoryId, CrateError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(CrateError::EmptyTitle);
        }
        if let Some(pid) = parent_id
            && !self.categories.iter().any(|c| &c.id == pid)
        {
            return Err(CrateError::CategoryNotFound(pid.clone()));
        }

        let id = self.allocate_category_id();
        self.categories.push(Category {
            id: id.clone(),
            name: trimmed.to_owned(),
            parent_id: parent_id.cloned(),
        });
        Ok(id)
    }

    /// Deletes a **Category** (cascading to child **Categories**) and prunes any **Sounds**
    /// left belonging to zero **Categories**.
    pub fn delete_category(&mut self, id: &CategoryId) -> Result<Vec<SoundId>, CrateError> {
        if id == &self.default_category_id {
            return Err(CrateError::CannotDeleteDefaultCategory);
        }
        if !self.categories.iter().any(|c| &c.id == id) {
            return Err(CrateError::CategoryNotFound(id.clone()));
        }

        let mut to_remove: HashSet<CategoryId> = HashSet::from([id.clone()]);
        loop {
            let mut added = false;
            for cat in &self.categories {
                if let Some(pid) = &cat.parent_id
                    && to_remove.contains(pid)
                    && !to_remove.contains(&cat.id)
                {
                    to_remove.insert(cat.id.clone());
                    added = true;
                }
            }
            if !added {
                break;
            }
        }

        self.categories.retain(|c| !to_remove.contains(&c.id));

        let mut pruned_sounds = Vec::new();
        self.sounds.retain_mut(|sound| {
            sound.categories.retain(|cid| !to_remove.contains(cid));
            if sound.categories.is_empty() {
                pruned_sounds.push(sound.id.clone());
                false
            } else {
                true
            }
        });

        Ok(pruned_sounds)
    }

    /// Finds a **Sound** by ID.
    #[must_use]
    pub fn find_sound(&self, id: &SoundId) -> Option<&Sound> {
        self.sounds.iter().find(|s| &s.id == id)
    }

    /// Finds a mutable **Sound** by ID.
    pub fn find_sound_mut(&mut self, id: &SoundId) -> Option<&mut Sound> {
        self.sounds.iter_mut().find(|s| &s.id == id)
    }

    /// Returns **Sounds** matching an optional substring query and optional **Category** filter.
    #[must_use]
    pub fn filter_sounds(&self, query: &str, category_id: Option<&CategoryId>) -> Vec<&Sound> {
        let needle = query.trim().to_lowercase();
        self.sounds
            .iter()
            .filter(|sound| {
                let in_category = match category_id {
                    Some(cid) => sound.categories.contains(cid),
                    None => true,
                };
                if !in_category {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                sound.title.to_lowercase().contains(&needle)
                    || sound
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_lowercase().contains(&needle))
            })
            .collect()
    }
}

/// Resolves the platform-standard default `crate.json` path.
pub fn default_crate_path() -> Result<PathBuf, CrateError> {
    let dirs = ProjectDirs::from("dev", "soundcrate", "SoundCrate").ok_or(CrateError::NoDataDir)?;
    Ok(dirs.data_local_dir().join("crate.json"))
}

/// Loads a **Crate** from `path`, returning a fresh default **Crate** if the file does not exist.
pub fn load_crate(path: &Path) -> Result<Crate, CrateError> {
    match fs::read_to_string(path) {
        Ok(raw) => {
            let mut krate: Crate = serde_json::from_str(&raw)?;
            krate.normalize_invariants();
            Ok(krate)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Crate::default()),
        Err(err) => Err(CrateError::Io(err)),
    }
}

/// Atomically persists a **Crate** to `path` as pretty-printed JSON.
pub fn save_crate(path: &Path, krate: &Crate) -> Result<(), CrateError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_path = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(krate)?;
    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Formats milliseconds as `m:ss` (or `h:mm:ss` for >= 1 hour).
#[must_use]
pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn derive_title_from_path(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled Sound")
        .to_owned()
}

fn normalize_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn paths_match(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_crate_path(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        dir.push(format!(
            "soundcrate_test_{}_{}.json",
            std::process::id(),
            name
        ));
        dir
    }

    #[test]
    fn adding_same_path_twice_deduplicates_and_merges_categories() {
        let mut krate = Crate::default();
        let memes = krate.create_category("Memes", None).unwrap();

        let first = krate
            .add_sound(Path::new("/tmp/airhorn.mp3"), None, Some(1500), None)
            .unwrap();
        let second = krate
            .add_sound(
                Path::new("/tmp/airhorn.mp3"),
                None,
                Some(1500),
                Some(&memes),
            )
            .unwrap();

        let id1 = match first {
            AddSoundOutcome::Added(id) => id,
            other => panic!("expected Added, got {other:?}"),
        };
        assert_eq!(second, AddSoundOutcome::AlreadyExists(id1.clone()));
        assert_eq!(krate.sounds.len(), 1);
        assert_eq!(krate.sounds[0].title, "airhorn");
        assert_eq!(krate.sounds[0].categories.len(), 2);
    }

    #[test]
    fn deleting_category_cascades_children_and_prunes_orphaned_sounds() {
        let mut krate = Crate::default();
        let parent = krate.create_category("Games", None).unwrap();
        let child = krate.create_category("FPS", Some(&parent)).unwrap();
        let other = krate.create_category("Music", None).unwrap();

        let orphan = match krate
            .add_sound(
                Path::new("/tmp/headshot.wav"),
                None,
                Some(900),
                Some(&child),
            )
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };

        let shared = match krate
            .add_sound(
                Path::new("/tmp/victory.wav"),
                None,
                Some(2200),
                Some(&child),
            )
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };
        krate
            .add_sound(Path::new("/tmp/victory.wav"), None, None, Some(&other))
            .unwrap();

        let pruned = krate.delete_category(&parent).unwrap();
        assert_eq!(pruned, vec![orphan]);
        assert!(krate.find_sound(&shared).is_some());
        assert_eq!(krate.find_sound(&shared).unwrap().categories, vec![other]);
        assert!(
            !krate
                .categories
                .iter()
                .any(|c| c.id == parent || c.id == child)
        );
    }

    #[test]
    fn cannot_delete_default_category() {
        let mut krate = Crate::default();
        let default_id = krate.default_category_id.clone();
        let err = krate.delete_category(&default_id).unwrap_err();
        assert!(matches!(err, CrateError::CannotDeleteDefaultCategory));
    }

    #[test]
    fn save_and_load_roundtrip_preserves_state() {
        let path = temp_crate_path("roundtrip");
        let _ = fs::remove_file(&path);

        let mut krate = Crate::default();
        krate.settings.master_volume = 0.6;
        krate.settings.monitor_device = Some("Headphones".to_owned());
        krate
            .add_sound(Path::new("/tmp/ding.wav"), Some("Ding!"), Some(800), None)
            .unwrap();

        save_crate(&path, &krate).unwrap();
        let loaded = load_crate(&path).unwrap();
        assert_eq!(loaded, krate);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn relocate_sound_rejects_duplicate_paths() {
        let mut krate = Crate::default();
        let a = match krate
            .add_sound(Path::new("/tmp/a.wav"), None, None, None)
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };
        krate
            .add_sound(Path::new("/tmp/b.wav"), None, None, None)
            .unwrap();

        let err = krate
            .relocate_sound(&a, Path::new("/tmp/b.wav"), None)
            .unwrap_err();
        assert!(matches!(err, CrateError::DuplicateSoundPath(_)));
    }

    #[test]
    fn filter_sounds_matches_title_and_filename_case_insensitively() {
        let mut krate = Crate::default();
        krate
            .add_sound(Path::new("/tmp/sfx_horn.wav"), Some("Airhorn"), None, None)
            .unwrap();
        krate
            .add_sound(Path::new("/tmp/drum_roll.mp3"), Some("Snare"), None, None)
            .unwrap();

        assert_eq!(krate.filter_sounds("horn", None).len(), 1);
        assert_eq!(krate.filter_sounds("DRUM_ROLL", None).len(), 1);
        assert_eq!(krate.filter_sounds("", None).len(), 2);
        assert!(krate.filter_sounds("nonexistent", None).is_empty());
    }

    #[test]
    fn normalize_invariants_repairs_missing_default_category_and_orphan_sounds() {
        let mut krate = Crate::default();
        let id = match krate
            .add_sound(Path::new("/tmp/orphan.wav"), None, None, None)
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };
        krate.categories.clear();
        krate.sounds[0].categories = vec![CategoryId::new("missing_cat")];

        krate.normalize_invariants();

        assert_eq!(krate.categories.len(), 1);
        assert_eq!(krate.categories[0].id, krate.default_category_id);
        assert_eq!(
            krate.find_sound(&id).unwrap().categories,
            vec![krate.default_category_id.clone()]
        );
    }
}
