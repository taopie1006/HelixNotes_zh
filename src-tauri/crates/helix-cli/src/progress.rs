//! The live display of a sync on a terminal: a bar over the files being looked at, the running
//! counts of what was transferred, and the file in hand. It draws on stderr, and only when that is
//! a terminal, so output that is piped or redirected (cron, an agent) is exactly what it was.

use helix_sync::sync::SyncEvent;
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use std::cell::Cell;
use std::time::Duration;

pub struct Reporter {
    bar: ProgressBar,
    /// Also say what happens to every file, not just how many.
    verbose: bool,
    uploaded: Cell<u32>,
    downloaded: Cell<u32>,
    deleted: Cell<u32>,
    conflicts: Cell<u32>,
}

impl Reporter {
    pub fn new(show: bool, verbose: bool) -> Self {
        let target = if show {
            ProgressDrawTarget::stderr()
        } else {
            ProgressDrawTarget::hidden()
        };
        let bar = ProgressBar::with_draw_target(None, target);
        bar.set_style(
            ProgressStyle::with_template("{spinner:.cyan} {wide_msg}").expect("a valid template"),
        );
        bar.enable_steady_tick(Duration::from_millis(100));
        Reporter {
            bar,
            verbose,
            uploaded: Cell::new(0),
            downloaded: Cell::new(0),
            deleted: Cell::new(0),
            conflicts: Cell::new(0),
        }
    }

    /// The engine's phases: "listing" and "syncing"; the CLI adds "checking".
    pub fn phase(&self, phase: &str) {
        self.bar.set_message(match phase {
            "checking" => "Checking the notes' front matter…",
            "listing" => "Reading the server and the vault…",
            _ => "Syncing…",
        });
    }

    pub fn event(&self, event: SyncEvent) {
        match event {
            SyncEvent::Planned { total } => {
                self.bar.set_style(
                    ProgressStyle::with_template(
                        "{spinner:.cyan} [{bar:30.cyan/blue}] {pos}/{len}  {wide_msg}",
                    )
                    .expect("a valid template")
                    .progress_chars("━╸─"),
                );
                self.bar.set_length(total as u64);
                self.bar.set_position(0);
                self.bar.set_message(self.counts());
            }
            SyncEvent::Checking { index, path } => {
                self.bar.set_position(index as u64 - 1);
                self.bar.set_message(format!("{}  {path}", self.counts()));
            }
            SyncEvent::Uploaded(path) => self.did(&self.uploaded, "↑ uploaded", path),
            SyncEvent::Downloaded(path) => self.did(&self.downloaded, "↓ downloaded", path),
            SyncEvent::DeletedHere(path) => self.did(&self.deleted, "✕ deleted here", path),
            SyncEvent::DeletedOnServer(path) => {
                self.did(&self.deleted, "✕ deleted on the server", path)
            }
            SyncEvent::Conflict(path) => self.did(&self.conflicts, "⚠ conflict, kept both", path),
        }
    }

    fn did(&self, count: &Cell<u32>, what: &str, path: &str) {
        count.set(count.get() + 1);
        if self.verbose {
            let line = format!("  {what} {path}");
            if self.bar.is_hidden() {
                eprintln!("{line}");
            } else {
                self.bar.println(line);
            }
        }
    }

    fn counts(&self) -> String {
        let mut text = format!(
            "↑{} ↓{} ✕{}",
            self.uploaded.get(),
            self.downloaded.get(),
            self.deleted.get()
        );
        if self.conflicts.get() > 0 {
            text.push_str(&format!(" ⚠{}", self.conflicts.get()));
        }
        text
    }

    /// Takes the display off the screen, so what is printed next starts on a clean line.
    pub fn finish(&self) {
        self.bar.finish_and_clear();
    }
}

impl Drop for Reporter {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_follow_the_events_and_show_conflicts_only_when_there_are_some() {
        let reporter = Reporter::new(false, false);
        assert_eq!(reporter.counts(), "↑0 ↓0 ✕0");
        reporter.event(SyncEvent::Uploaded("a.md"));
        reporter.event(SyncEvent::Uploaded("b.md"));
        reporter.event(SyncEvent::Downloaded("c.md"));
        reporter.event(SyncEvent::DeletedHere("d.md"));
        reporter.event(SyncEvent::DeletedOnServer("e.md"));
        assert_eq!(reporter.counts(), "↑2 ↓1 ✕2");
        reporter.event(SyncEvent::Conflict("f.md"));
        assert_eq!(reporter.counts(), "↑2 ↓1 ✕2 ⚠1");
    }

    #[test]
    fn the_bar_follows_the_plan_and_the_file_in_hand() {
        let reporter = Reporter::new(false, false);
        reporter.event(SyncEvent::Planned { total: 3 });
        assert_eq!(reporter.bar.length(), Some(3));
        reporter.event(SyncEvent::Checking {
            index: 2,
            path: "Work/Plan.md",
        });
        assert_eq!(reporter.bar.position(), 1);
        assert!(reporter.bar.is_hidden());
    }
}
