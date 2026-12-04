//! The **Crate** plus the filesystem work around it, independent of any UI.
//!
//! Keeping this separate from the window means the whole add/remove/rename/relocate path can be
//! tested without a display, and the UI layer only has to render state.

use crate::audio::decoder::{is_supported_audio_extension, probe_audio_metadata};
use crate::crate_store::{
    AddSoundOutcome, Crate, Id, Sound, default_crate_path, format_duration_ms, load_crate,
    save_crate,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tracing::{error, warn};

/// How long to wait after the last change before writing the **Crate** to disk.
const SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

/// What one add operation did, phrased for the banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddReport {
    pub added: usize,
    pub failed: usize,
    pub already_present: usize,
    pub first: Option<Id>,
    pub message: String,
    pub is_error: bool,
}

/// The open **Crate** and its on-disk location.
pub struct Library {
    pub path: PathBuf,
    pub krate: Crate,
    dirty_since: Option<Instant>,
}

impl Library {
    /// Loads the **Crate** at `path`, starting empty if it cannot be read.
    pub fn open(path: PathBuf) -> Self {
        let krate = match load_crate(&path) {
            Ok(krate) => krate,
            Err(err) => {
                error!(path = %path.display(), error = %err, "failed to load crate; starting empty");
                Crate::default()
            }
        };
        Self {
            path,
            krate,
            dirty_since: None,
        }
    }

    /// Opens the default platform **Crate**.
    pub fn open_default() -> Result<Self, crate::crate_store::CrateError> {
        Ok(Self::open(default_crate_path()?))
    }

    /// Adds the given files (and directories) to the **Crate**.
    pub fn add_paths(&mut self, paths: &[PathBuf]) -> AddReport {
        let files = expand_audio_paths(paths);
        if files.is_empty() {
            return AddReport {
                added: 0,
                failed: 0,
                already_present: 0,
                first: None,
                message: "No supported audio files found.".to_owned(),
                is_error: false,
            };
        }

        let (mut added, mut failed, mut already, mut first) = (0, 0, 0, None);
        for path in files {
            let duration = match probe_audio_metadata(&path) {
                Ok(meta) => meta.duration_ms,
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "failed to probe audio file");
                    failed += 1;
                    continue;
                }
            };
            match self.krate.add_sound(&path, duration, None) {
                Ok(AddSoundOutcome::Added(id)) => {
                    added += 1;
                    first.get_or_insert(id);
                }
                Ok(AddSoundOutcome::AlreadyExists(id)) => {
                    already += 1;
                    first.get_or_insert(id);
                }
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "failed to add sound");
                    failed += 1;
                }
            }
        }

        if added > 0 {
            self.save();
        }

        let (message, is_error) = if added > 0 {
            match failed {
                0 => (String::new(), false),
                f => (
                    format!("Added {added} sound(s); {f} could not be decoded."),
                    false,
                ),
            }
        } else if failed > 0 && already > 0 {
            (
                format!("{already} already in your Crate; {failed} could not be decoded."),
                true,
            )
        } else if failed > 0 {
            (
                "None of the selected files could be decoded.".to_owned(),
                true,
            )
        } else {
            ("Those files are already in your Crate.".to_owned(), false)
        };

        AddReport {
            added,
            failed,
            already_present: already,
            first,
            message,
            is_error,
        }
    }

    /// **Sounds** matching `query`, in insertion order.
    pub fn filtered(&self, query: &str) -> Vec<&Sound> {
        self.krate.filter_sounds(query, None)
    }

    pub fn total(&self) -> usize {
        self.krate.sounds.len()
    }

    pub fn find(&self, id: &Id) -> Option<&Sound> {
        self.krate.find_sound(id)
    }

    pub fn rename(&mut self, id: &Id, title: &str) -> Result<(), crate::crate_store::CrateError> {
        self.krate.rename_sound(id, title)?;
        self.save();
        Ok(())
    }

    pub fn relocate(
        &mut self,
        id: &Id,
        path: &Path,
    ) -> Result<Option<u64>, Box<dyn std::error::Error>> {
        let meta = probe_audio_metadata(path)?;
        self.krate.relocate_sound(id, path, meta.duration_ms)?;
        self.save();
        Ok(meta.duration_ms)
    }

    pub fn remove(&mut self, id: &Id) -> Result<Sound, crate::crate_store::CrateError> {
        let removed = self.krate.remove_sound(id)?;
        self.save();
        Ok(removed)
    }

    /// Writes the **Crate** to disk immediately.
    pub fn save(&mut self) {
        if let Err(err) = save_crate(&self.path, &self.krate) {
            error!(path = %self.path.display(), error = %err, "failed to save crate");
        }
        self.dirty_since = None;
    }

    /// Marks the **Crate** for a debounced save.
    pub fn touch(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    /// Saves if a change has been pending for [`SAVE_DEBOUNCE`].
    pub fn flush_if_due(&mut self) {
        if self
            .dirty_since
            .is_some_and(|at| at.elapsed() >= SAVE_DEBOUNCE)
        {
            self.save();
        }
    }

    /// Saves any pending change, e.g. on shutdown.
    pub fn flush(&mut self) {
        if self.dirty_since.is_some() {
            self.save();
        }
    }

    pub fn has_pending_save(&self) -> bool {
        self.dirty_since.is_some()
    }
}

/// Formats a duration for the sound list.
pub fn duration_label(ms: Option<u64>) -> String {
    ms.map(format_duration_ms)
        .unwrap_or_else(|| "--:--".to_owned())
}

/// Expands directories into the audio files they contain (four levels deep).
pub fn expand_audio_paths(paths: &[impl AsRef<Path>]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        let path = path.as_ref();
        if path.is_dir() {
            collect_audio_files(path, &mut out, 0);
        } else if is_supported_audio_extension(path) {
            out.push(path.to_path_buf());
        }
    }
    out
}

fn collect_audio_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_audio_files(&path, out, depth + 1);
        } else if is_supported_audio_extension(&path) {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{scratch_dir, write_wav};
    use std::fs;

    #[test]
    fn add_paths_adds_supported_files_and_reports_length() {
        let dir = scratch_dir("add");
        let wav = dir.join("airhorn.wav");
        write_wav(&wav, 500);

        let mut library = Library::open(dir.join("crate.json"));
        let report = library.add_paths(std::slice::from_ref(&wav));

        assert_eq!(report.added, 1);
        assert_eq!(report.failed, 0);
        assert!(report.first.is_some());
        assert_eq!(library.total(), 1);

        let sound = library.filtered("airhorn").remove(0);
        assert_eq!(sound.title, "airhorn");
        let duration = sound.duration_ms.expect("duration probed");
        assert!((450..=550).contains(&duration), "duration {duration}");

        // The header must not leave a `duration_text` of "--:--" in the UI.
        assert_ne!(duration_label(sound.duration_ms), "--:--");
    }

    #[test]
    fn adding_the_same_file_twice_does_not_duplicate_it() {
        let dir = scratch_dir("dupe");
        let wav = dir.join("boom.wav");
        write_wav(&wav, 200);

        let mut library = Library::open(dir.join("crate.json"));
        library.add_paths(std::slice::from_ref(&wav));
        let report = library.add_paths(&[wav]);

        assert_eq!(report.added, 0);
        assert_eq!(report.already_present, 1);
        assert_eq!(library.total(), 1);
    }

    #[test]
    fn unsupported_files_are_ignored_with_an_informational_message() {
        let dir = scratch_dir("reject");
        let txt = dir.join("notes.txt");
        fs::write(&txt, "not audio").unwrap();

        let mut library = Library::open(dir.join("crate.json"));
        let report = library.add_paths(&[txt]);

        assert_eq!(report.added, 0);
        assert!(!report.is_error, "a filtered-out file is not an error");
        assert_eq!(report.message, "No supported audio files found.");
        assert_eq!(library.total(), 0);
    }

    #[test]
    fn a_corrupt_audio_file_is_reported_as_an_error() {
        let dir = scratch_dir("corrupt");
        let wav = dir.join("broken.wav");
        fs::write(&wav, b"RIFFnot really a wav").unwrap();

        let mut library = Library::open(dir.join("crate.json"));
        let report = library.add_paths(&[wav]);

        assert_eq!(report.added, 0);
        assert_eq!(report.failed, 1);
        assert!(report.is_error);
        assert_eq!(library.total(), 0);
    }

    #[test]
    fn a_mixed_batch_reports_both_counts() {
        let dir = scratch_dir("mixed");
        let good = dir.join("good.wav");
        let bad = dir.join("bad.wav");
        write_wav(&good, 100);
        fs::write(&bad, b"RIFFnot really a wav").unwrap();

        let mut library = Library::open(dir.join("crate.json"));
        let report = library.add_paths(&[good, bad]);

        assert_eq!(report.added, 1);
        assert_eq!(report.failed, 1);
        assert!(!report.is_error, "one good file still landed");
        assert_eq!(report.message, "Added 1 sound(s); 1 could not be decoded.");
        assert_eq!(library.total(), 1);
    }

    #[test]
    fn rename_and_remove_persist_across_reopen() {
        let dir = scratch_dir("persist");
        let wav = dir.join("bruh.wav");
        write_wav(&wav, 100);
        let crate_path = dir.join("crate.json");

        let mut library = Library::open(crate_path.clone());
        library.add_paths(&[wav]);
        let id = library.filtered("").remove(0).id.clone();
        library.rename(&id, "Bruh (meme)").unwrap();
        library.flush();

        let reopened = Library::open(crate_path.clone());
        assert_eq!(reopened.total(), 1);
        assert_eq!(reopened.find(&id).unwrap().title, "Bruh (meme)");

        let mut reopened = reopened;
        reopened.remove(&id).unwrap();
        reopened.flush();
        assert_eq!(Library::open(crate_path).total(), 0);
    }

    #[test]
    fn filter_matches_title_and_file_name_case_insensitively() {
        let dir = scratch_dir("filter");
        let first = dir.join("airhorn.wav");
        let second = dir.join("trombone.wav");
        write_wav(&first, 100);
        write_wav(&second, 100);

        let mut library = Library::open(dir.join("crate.json"));
        library.add_paths(&[first, second]);

        assert_eq!(library.filtered("AIR").len(), 1);
        assert_eq!(library.filtered("trombone").len(), 1);
        assert_eq!(library.filtered("").len(), 2);
        assert!(library.filtered("nothing").is_empty());
    }

    #[test]
    fn directories_are_expanded_into_their_audio_files() {
        let dir = scratch_dir("recurse");
        let nested = dir.join("nested");
        fs::create_dir_all(&nested).unwrap();
        write_wav(&dir.join("one.wav"), 50);
        write_wav(&nested.join("two.wav"), 50);
        fs::write(dir.join("readme.txt"), "x").unwrap();

        let found = expand_audio_paths(&[dir]);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|p| p.extension().unwrap() == "wav"));
    }
}
