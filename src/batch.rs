//! A sequential production queue for whole scripts.
//!
//! Each job is a text file. The UI starts one job at a time on the engine
//! thread, so the model, voice and synthesis cache are reused instead of being
//! loaded once per file. A failed job is retried up to three times and then
//! isolated: the queue moves on without losing the successful files.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};
use crate::paths;

/// Retries after the first attempt. A script is therefore tried at most four
/// times: the initial run and three retries.
pub const MAX_RETRIES: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BatchStatus {
    #[default]
    Queued,
    Running,
    Done,
    Failed,
}

impl BatchStatus {
    pub fn label(self) -> &'static str {
        match self {
            BatchStatus::Queued => "Queued",
            BatchStatus::Running => "Running",
            BatchStatus::Done => "Done",
            BatchStatus::Failed => "Failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchJob {
    pub id: u64,
    pub path: PathBuf,
    #[serde(default)]
    pub status: BatchStatus,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub output: Option<PathBuf>,
    #[serde(default)]
    pub error: Option<String>,
    /// True when this job was running or queued when the previous process
    /// stopped. The Production page marks recovered work.
    #[serde(default)]
    pub recovered: bool,
}

impl BatchJob {
    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// A completed run, a permanent failure or queued work waiting its turn.
    pub fn is_pending(&self) -> bool {
        matches!(self.status, BatchStatus::Queued | BatchStatus::Running)
    }

    pub fn retries_used(&self) -> u32 {
        self.attempts.saturating_sub(1)
    }
}

/// Everything one queue start needs to build an export request.
#[derive(Clone, Debug)]
pub struct BatchStart {
    pub index: usize,
    pub id: u64,
    pub path: PathBuf,
    pub text: String,
    pub name: String,
    pub folder: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchQueue {
    pub jobs: Vec<BatchJob>,
    pub paused: bool,
    /// Base folder for rendered files. Empty means "use the configured export
    /// folder"; the app fills it in when the queue first starts.
    pub output_dir: PathBuf,
    /// Put every script into its own subfolder under `output_dir`.
    pub per_job_folder: bool,
    next_id: u64,
}

impl Default for BatchQueue {
    fn default() -> Self {
        Self {
            jobs: Vec::new(),
            paused: true,
            output_dir: PathBuf::new(),
            per_job_folder: false,
            next_id: 1,
        }
    }
}

impl BatchQueue {
    pub fn add(&mut self, path: PathBuf) -> Result<usize> {
        if !path.is_file() {
            return Err(AppError::msg(format!(
                "The script file does not exist: {}",
                path.display()
            )));
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| AppError::io("read the queue script", &path, e))?;
        if text.trim().is_empty() {
            return Err(AppError::msg(format!(
                "The script {} is empty.",
                path.display()
            )));
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.jobs.push(BatchJob {
            id,
            path,
            status: BatchStatus::Queued,
            attempts: 0,
            output: None,
            error: None,
            recovered: false,
        });
        Ok(self.jobs.len() - 1)
    }

    /// The engine reports a running job by its row index, so the rows must not
    /// move while one is active. Adding to the end remains safe.
    fn order_is_mutable(&self) -> bool {
        self.active().is_none()
    }

    pub fn remove(&mut self, index: usize) -> Option<BatchJob> {
        if index >= self.jobs.len() || !self.order_is_mutable() {
            return None;
        }
        Some(self.jobs.remove(index))
    }

    pub fn clear_finished(&mut self) {
        if !self.order_is_mutable() {
            return;
        }
        self.jobs.retain(|job| {
            !matches!(
                job.status,
                BatchStatus::Done | BatchStatus::Failed
            )
        });
    }

    pub fn move_up(&mut self, index: usize) -> usize {
        if index == 0 || index >= self.jobs.len() || !self.order_is_mutable() {
            return index;
        }
        self.jobs.swap(index - 1, index);
        index - 1
    }

    pub fn move_down(&mut self, index: usize) -> usize {
        if index + 1 >= self.jobs.len() || !self.order_is_mutable() {
            return index;
        }
        self.jobs.swap(index, index + 1);
        index + 1
    }

    /// Prioritises one job by moving it to the front of the queue.
    pub fn promote(&mut self, index: usize) -> usize {
        if index == 0 || index >= self.jobs.len() || !self.order_is_mutable() {
            return index;
        }
        let job = self.jobs.remove(index);
        self.jobs.insert(0, job);
        0
    }

    pub fn pending(&self) -> usize {
        self.jobs.iter().filter(|job| job.is_pending()).count()
    }

    pub fn done(&self) -> usize {
        self.jobs
            .iter()
            .filter(|job| job.status == BatchStatus::Done)
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.jobs
            .iter()
            .filter(|job| job.status == BatchStatus::Failed)
            .count()
    }

    pub fn active(&self) -> Option<usize> {
        self.jobs
            .iter()
            .position(|job| job.status == BatchStatus::Running)
    }

    /// Picks the first queued script, marks it running and loads its text. A
    /// missing or unreadable file is isolated as a permanent failure.
    pub fn start_next(&mut self) -> Option<Result<BatchStart>> {
        if self.paused || self.active().is_some() {
            return None;
        }
        let index = self
            .jobs
            .iter()
            .position(|job| job.status == BatchStatus::Queued)?;
        let job = &mut self.jobs[index];
        job.status = BatchStatus::Running;
        job.attempts = job.attempts.saturating_add(1);
        job.error = None;
        job.recovered = false;
        let path = job.path.clone();
        let id = job.id;
        let name = job.name();
        let folder = if self.per_job_folder {
            let stem = paths::sanitize_stem(&name).unwrap_or_else(|| "script".to_string());
            self.output_dir.join(stem)
        } else {
            self.output_dir.clone()
        };
        match fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() => Some(Ok(BatchStart {
                index,
                id,
                path,
                text,
                name,
                folder,
            })),
            Ok(_) => {
                self.fail_permanently(index, "the script is empty".to_string());
                Some(Err(AppError::msg(format!(
                    "The script {} is empty; the queue moved on.",
                    path.display()
                ))))
            }
            Err(error) => {
                self.fail_permanently(
                    index,
                    format!("could not read the script: {error}"),
                );
                Some(Err(AppError::io("read the queue script", &path, error)))
            }
        }
    }

    pub fn succeeded(&mut self, index: usize, output: PathBuf) {
        if let Some(job) = self.jobs.get_mut(index) {
            job.status = BatchStatus::Done;
            job.output = Some(output);
            job.error = None;
            job.recovered = false;
        }
    }

    /// Records a failed attempt. The job returns to Queued while retries
    /// remain; after that it is Failed and the rest of the queue continues.
    pub fn failed(&mut self, index: usize, error: String) {
        let Some(job) = self.jobs.get_mut(index) else {
            return;
        };
        job.error = Some(error);
        let retries_used = job.attempts.saturating_sub(1);
        if retries_used < MAX_RETRIES {
            job.status = BatchStatus::Queued;
        } else {
            job.status = BatchStatus::Failed;
        }
    }

    fn fail_permanently(&mut self, index: usize, error: String) {
        if let Some(job) = self.jobs.get_mut(index) {
            job.status = BatchStatus::Failed;
            job.error = Some(error);
        }
    }

    /// Stops a running job without treating it as a failed attempt. Used when
    /// the user stops the queue.
    pub fn cancel_running(&mut self) {
        if let Some(index) = self.active() {
            if let Some(job) = self.jobs.get_mut(index) {
                job.status = BatchStatus::Queued;
                job.attempts = job.attempts.saturating_sub(1);
                job.error = Some("stopped by the user".to_string());
            }
        }
    }

    /// Marks any running job as queued after an unintended exit. Attempts are
    /// preserved so a crash loop cannot retry forever.
    pub fn recover_after_crash(&mut self) {
        for job in &mut self.jobs {
            if job.status == BatchStatus::Running {
                job.status = BatchStatus::Queued;
                job.recovered = true;
                job.error = Some("interrupted by the last exit; ready to resume".to_string());
            }
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let mut queue: Self = serde_json::from_str(text).ok()?;
        if queue.next_id == 0 {
            queue.next_id = queue.jobs.iter().map(|job| job.id).max().unwrap_or(0) + 1;
        }
        queue.recover_after_crash();
        Some(queue)
    }

    /// The folder a job's audio should be written to, creating it if needed.
    pub fn prepare_folder(&self, folder: &Path) -> Result<()> {
        fs::create_dir_all(folder)
            .map_err(|e| AppError::io("create the queue output folder", folder, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "bdtts-queue-{tag}-{}-{}.txt",
            std::process::id(),
            paths::serial()
        ));
        fs::write(&path, format!("This is {tag}.")).expect("script");
        path
    }

    #[test]
    fn a_job_is_retried_three_times_then_isolated() {
        let mut queue = BatchQueue {
            paused: false,
            ..BatchQueue::default()
        };
        let path = script("retry");
        let index = queue.add(path.clone()).expect("add");
        queue.output_dir = std::env::temp_dir();
        assert_eq!(queue.pending(), 1);

        // initial + three retries = four failed attempts
        for attempt in 1..=4 {
            let start = queue.start_next().expect("a start").expect("text");
            assert_eq!(start.index, index);
            assert_eq!(queue.jobs[index].attempts, attempt);
            queue.failed(index, "model error".into());
            if attempt < 4 {
                assert_eq!(queue.jobs[index].status, BatchStatus::Queued);
            }
        }
        assert_eq!(queue.jobs[index].status, BatchStatus::Failed);
        assert_eq!(queue.failed_count(), 1);
        assert!(queue.start_next().is_none());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn pause_priority_and_reordering_keep_the_queue_predictable() {
        let mut queue = BatchQueue::default();
        let a = script("a");
        let b = script("b");
        let c = script("c");
        queue.add(a.clone()).expect("a");
        queue.add(b.clone()).expect("b");
        queue.add(c.clone()).expect("c");
        queue.output_dir = std::env::temp_dir();
        assert!(queue.start_next().is_none(), "a new queue starts paused");
        assert_eq!(queue.promote(2), 0);
        assert_eq!(queue.jobs[0].path, c);
        assert_eq!(queue.move_down(0), 1);
        assert_eq!(queue.jobs[1].path, c);
        queue.paused = false;
        assert_eq!(queue.start_next().expect("start").expect("text").path, a);
        let _ = fs::remove_file(a);
        let _ = fs::remove_file(b);
        let _ = fs::remove_file(c);
    }

    #[test]
    fn rows_cannot_move_or_disappear_while_a_job_is_running() {
        let mut queue = BatchQueue::default();
        let a = script("active-a");
        let b = script("active-b");
        queue.add(a.clone()).expect("a");
        queue.add(b.clone()).expect("b");
        queue.paused = false;
        queue.output_dir = std::env::temp_dir();
        let start = queue.start_next().expect("start").expect("text");
        assert_eq!(start.index, 0);
        assert!(queue.remove(0).is_none());
        assert_eq!(queue.move_down(0), 0);
        assert_eq!(queue.promote(1), 1);
        assert_eq!(queue.jobs[0].path, a);
        assert_eq!(queue.jobs[1].path, b);
        assert_eq!(queue.active(), Some(0));
        let _ = fs::remove_file(a);
        let _ = fs::remove_file(b);
    }

    #[test]
    fn queue_state_round_trips_and_running_jobs_recover_as_queued() {
        let mut queue = BatchQueue::default();
        queue.add(script("round-trip")).expect("add");
        queue.paused = false;
        queue.output_dir = PathBuf::from("C:\\out");
        let _ = queue.start_next();
        let back = BatchQueue::from_json(&queue.to_json()).expect("parse");
        assert_eq!(back.jobs.len(), 1);
        assert_eq!(back.jobs[0].status, BatchStatus::Queued);
        assert!(back.jobs[0].recovered);
        assert_eq!(back.output_dir, PathBuf::from("C:\\out"));
    }

    #[test]
    fn completed_and_failed_jobs_can_be_cleared_without_touching_pending_work() {
        let mut queue = BatchQueue::default();
        queue.add(script("keep")).expect("keep");
        queue.jobs.push(BatchJob {
            id: 99,
            path: PathBuf::from("done.txt"),
            status: BatchStatus::Done,
            attempts: 1,
            output: Some(PathBuf::from("done.wav")),
            error: None,
            recovered: false,
        });
        queue.clear_finished();
        assert_eq!(queue.jobs.len(), 1);
        assert_eq!(queue.jobs[0].status, BatchStatus::Queued);
    }

    #[test]
    fn per_job_folders_use_a_safe_script_stem() {
        let mut queue = BatchQueue {
            paused: false,
            per_job_folder: true,
            output_dir: PathBuf::from("C:\\out"),
            ..BatchQueue::default()
        };
        queue.add(script("per-job-folder")).expect("add");
        // The temp file stem carries the sanitised tag; the start folder must be
        // a direct child of the chosen base and must not contain separators.
        let start = queue.start_next().expect("start").expect("text");
        assert_eq!(start.folder.parent(), Some(Path::new("C:\\out")));
    }
}
