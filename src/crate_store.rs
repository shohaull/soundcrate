//! Domain model and JSON persistence for a SoundCrate **Crate**.

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

const DEFAULT_CATEGORY_ID: &str = "general";
const CURRENT_CRATE_VERSION: u32 = 1;

/// Identifier for a **Sound** or **Category** within a **Crate**.
///
/// Both kinds share one type: they are only ever compared against their own collection, and
/// keeping two newtypes meant two constructors, two `Display` impls, and two ID allocators.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(String);

impl Id {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Backwards-compatible aliases; the domain terms stay readable at call sites.
pub type SoundId = Id;
pub type CategoryId = Id;

#[derive(Debug, Error)]
pub enum CrateError {
    #[error("sound not found: {0}")]
    SoundNotFound(Id),

    #[error("category not found: {0}")]
    CategoryNotFound(Id),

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
    pub id: Id,
    pub path: PathBuf,
    pub title: String,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    pub categories: Vec<Id>,
}

impl Sound {
    pub fn exists_on_disk(&self) -> bool {
        self.path.is_file()
    }
}

/// A named, optionally nested grouping of **Sounds** inside a **Crate**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<Id>,
}

/// Persisted user audio settings alongside the **Crate**.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CrateSettings {
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    #[serde(default)]
    pub monitor_device: Option<String>,
}

impl Default for CrateSettings {
    fn default() -> Self {
        Self {
            master_volume: default_master_volume(),
            monitor_device: None,
        }
    }
}

fn default_master_volume() -> f32 {
    0.85
}

/// Result of attempting to add a file path to a **Crate**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddSoundOutcome {
    Added(Id),
    AlreadyExists(Id),
}

/// The persistent collection of **Sounds** and **Categories** managed by SoundCrate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Crate {
    #[serde(default = "Crate::default_version")]
    pub version: u32,
    #[serde(default = "default_category_id")]
    pub default_category_id: Id,
    #[serde(default)]
    pub settings: CrateSettings,
    #[serde(default)]
    pub categories: Vec<Category>,
    #[serde(default)]
    pub sounds: Vec<Sound>,
    #[serde(default = "Crate::default_next_seq")]
    next_seq: u64,
}

fn default_category_id() -> Id {
    Id::new(DEFAULT_CATEGORY_ID)
}

impl Default for Crate {
    fn default() -> Self {
        Self {
            version: CURRENT_CRATE_VERSION,
            default_category_id: default_category_id(),
            settings: CrateSettings::default(),
            categories: vec![Category {
                id: default_category_id(),
                name: "General".to_owned(),
                parent_id: None,
            }],
            sounds: Vec::new(),
            next_seq: 1,
        }
    }
}

impl Crate {
    fn default_version() -> u32 {
        CURRENT_CRATE_VERSION
    }

    fn default_next_seq() -> u64 {
        1
    }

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
                    name: "General".to_owned(),
                    parent_id: None,
                },
            );
        }

        let valid: HashSet<&Id> = self.categories.iter().map(|c| &c.id).collect();
        for sound in &mut self.sounds {
            sound.categories.retain(|id| valid.contains(id));
            if sound.categories.is_empty() {
                sound.categories.push(self.default_category_id.clone());
            }
        }
        self.settings.master_volume = self.settings.master_volume.clamp(0.0, 1.0);
    }

    /// Allocates the next free ID with the given prefix (`snd_` / `cat_`).
    fn allocate_id(&mut self, prefix: &str) -> Id {
        let taken: Vec<Id> = if prefix == "snd_" {
            self.sounds.iter().map(|s| s.id.clone()).collect()
        } else {
            self.categories.iter().map(|c| c.id.clone()).collect()
        };
        loop {
            let candidate = Id::new(format!("{prefix}{}", self.next_seq));
            self.next_seq = self.next_seq.saturating_add(1);
            if !taken.contains(&candidate) {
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
        duration_ms: Option<u64>,
        category_id: Option<&Id>,
    ) -> Result<AddSoundOutcome, CrateError> {
        let normalized = normalize_path(path);
        let target = match category_id {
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
            .find(|s| paths_match(&s.path, &normalized))
        {
            if !existing.categories.contains(&target) {
                existing.categories.push(target);
            }
            existing.duration_ms = existing.duration_ms.or(duration_ms);
            return Ok(AddSoundOutcome::AlreadyExists(existing.id.clone()));
        }

        let id = self.allocate_id("snd_");
        self.sounds.push(Sound {
            id: id.clone(),
            title: derive_title(&normalized),
            path: normalized,
            duration_ms,
            categories: vec![target],
        });
        Ok(AddSoundOutcome::Added(id))
    }

    /// Removes a **Sound** from the **Crate** without modifying the file on disk.
    pub fn remove_sound(&mut self, id: &Id) -> Result<Sound, CrateError> {
        let pos = self
            .sounds
            .iter()
            .position(|s| &s.id == id)
            .ok_or_else(|| CrateError::SoundNotFound(id.clone()))?;
        Ok(self.sounds.remove(pos))
    }

    /// Renames a **Sound**'s display title.
    pub fn rename_sound(&mut self, id: &Id, new_title: &str) -> Result<(), CrateError> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Err(CrateError::EmptyTitle);
        }
        self.find_sound_mut(id)?.title = trimmed.to_owned();
        Ok(())
    }

    /// Updates a **Sound**'s external file path (e.g. after relocating a missing file).
    pub fn relocate_sound(
        &mut self,
        id: &Id,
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
        let sound = self.find_sound_mut(id)?;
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
        parent_id: Option<&Id>,
    ) -> Result<Id, CrateError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(CrateError::EmptyTitle);
        }
        if let Some(pid) = parent_id
            && !self.categories.iter().any(|c| &c.id == pid)
        {
            return Err(CrateError::CategoryNotFound(pid.clone()));
        }

        let id = self.allocate_id("cat_");
        self.categories.push(Category {
            id: id.clone(),
            name: trimmed.to_owned(),
            parent_id: parent_id.cloned(),
        });
        Ok(id)
    }

    /// Deletes a **Category** (cascading to child **Categories**) and prunes any **Sounds**
    /// left belonging to zero **Categories**.
    pub fn delete_category(&mut self, id: &Id) -> Result<Vec<Id>, CrateError> {
        if id == &self.default_category_id {
            return Err(CrateError::CannotDeleteDefaultCategory);
        }
        if !self.categories.iter().any(|c| &c.id == id) {
            return Err(CrateError::CategoryNotFound(id.clone()));
        }

        // Collect the subtree, repeating until no new children appear.
        let mut doomed: HashSet<Id> = HashSet::from([id.clone()]);
        loop {
            let before = doomed.len();
            for cat in &self.categories {
                if cat.parent_id.as_ref().is_some_and(|p| doomed.contains(p)) {
                    doomed.insert(cat.id.clone());
                }
            }
            if doomed.len() == before {
                break;
            }
        }

        self.categories.retain(|c| !doomed.contains(&c.id));

        let mut pruned = Vec::new();
        self.sounds.retain_mut(|sound| {
            sound.categories.retain(|cid| !doomed.contains(cid));
            if sound.categories.is_empty() {
                pruned.push(sound.id.clone());
                false
            } else {
                true
            }
        });
        Ok(pruned)
    }

    pub fn find_sound(&self, id: &Id) -> Option<&Sound> {
        self.sounds.iter().find(|s| &s.id == id)
    }

    fn find_sound_mut(&mut self, id: &Id) -> Result<&mut Sound, CrateError> {
        self.sounds
            .iter_mut()
            .find(|s| &s.id == id)
            .ok_or_else(|| CrateError::SoundNotFound(id.clone()))
    }

    /// Returns **Sounds** matching an optional substring query and optional **Category** filter.
    pub fn filter_sounds(&self, query: &str, category_id: Option<&Id>) -> Vec<&Sound> {
        let needle = query.trim().to_lowercase();
        self.sounds
            .iter()
            .filter(|sound| category_id.is_none_or(|cid| sound.categories.contains(cid)))
            .filter(|sound| {
                needle.is_empty()
                    || sound.title.to_lowercase().contains(&needle)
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
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(serde_json::to_string_pretty(krate)?.as_bytes())?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Formats milliseconds as `m:ss` (or `h:mm:ss` for >= 1 hour).
pub fn format_duration_ms(ms: u64) -> String {
    let (h, m, s) = (ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn derive_title(path: &Path) -> String {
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
            .add_sound(Path::new("/tmp/airhorn.mp3"), Some(1500), None)
            .unwrap();
        let second = krate
            .add_sound(Path::new("/tmp/airhorn.mp3"), Some(1500), Some(&memes))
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
            .add_sound(Path::new("/tmp/headshot.wav"), Some(900), Some(&child))
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };

        let shared = match krate
            .add_sound(Path::new("/tmp/victory.wav"), Some(2200), Some(&child))
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };
        krate
            .add_sound(Path::new("/tmp/victory.wav"), None, Some(&other))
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
            .add_sound(Path::new("/tmp/ding.wav"), Some(800), None)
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
            .add_sound(Path::new("/tmp/a.wav"), None, None)
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };
        krate
            .add_sound(Path::new("/tmp/b.wav"), None, None)
            .unwrap();

        let err = krate
            .relocate_sound(&a, Path::new("/tmp/b.wav"), None)
            .unwrap_err();
        assert!(matches!(err, CrateError::DuplicateSoundPath(_)));
    }

    #[test]
    fn filter_sounds_matches_title_and_filename_case_insensitively() {
        let mut krate = Crate::default();
        let horn = match krate
            .add_sound(Path::new("/tmp/sfx_horn.wav"), None, None)
            .unwrap()
        {
            AddSoundOutcome::Added(id) => id,
            _ => unreachable!(),
        };
        krate.rename_sound(&horn, "Airhorn").unwrap();
        krate
            .add_sound(Path::new("/tmp/drum_roll.mp3"), None, None)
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
            .add_sound(Path::new("/tmp/orphan.wav"), None, None)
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
