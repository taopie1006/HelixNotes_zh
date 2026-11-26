//! What a sync prints after its summary line: which files changed here, and a pointer to any
//! conflict copy it made.

use crate::normalize::Finding;
use helix_sync::sync::is_conflict_copy;
use std::collections::BTreeSet;

/// The files a summary names itself; past this the count in the summary line is enough.
const LISTED_FILES: usize = 5;

pub fn event_name(engine_event: &str) -> &'static str {
    // The engine calls a file it created or overwrote "modify"; say what happened to the file.
    match engine_event {
        "remove" => "removed",
        _ => "written",
    }
}

/// The lines printed after the summary.
pub fn lines(changed: &[(String, &str)], verbose: bool) -> Vec<String> {
    let mut lines = Vec::new();
    // With -v every file was already named as it happened.
    if !verbose && changed.len() <= LISTED_FILES {
        for (path, event) in changed {
            lines.push(format!("  {} {path}", event_name(event)));
        }
    }
    let copies: Vec<&str> = changed
        .iter()
        .map(|(path, _)| path.as_str())
        .filter(|path| is_conflict_copy(path))
        .collect();
    if !copies.is_empty() {
        let shown = copies[..copies.len().min(LISTED_FILES)].join(", ");
        let more = copies.len().saturating_sub(LISTED_FILES);
        let names = if more == 0 {
            shown
        } else {
            format!("{shown} and {more} more")
        };
        lines.push(format!(
            "Both versions were kept after a conflict; merge and delete the copy: {names}"
        ));
    }
    lines
}

/// What a sync did to notes edited here before it ran: those it brought up to what the app saves,
/// and those it could not touch.
pub fn front_matter_lines(findings: &[Finding]) -> Vec<String> {
    let mut lines = Vec::new();
    let fixed: Vec<&Finding> = findings.iter().filter(|f| f.problem.fixed()).collect();
    let notes = fixed
        .iter()
        .map(|f| f.path.as_str())
        .collect::<BTreeSet<_>>();
    if !notes.is_empty() {
        lines.push(format!(
            "Updated the front matter of {} {}, as the app does when it saves one:",
            notes.len(),
            if notes.len() == 1 { "note" } else { "notes" }
        ));
        // One line per note, saying everything done to it.
        let mut by_note: Vec<(&str, Vec<String>)> = Vec::new();
        for finding in &fixed {
            let what = finding.problem.describe(true);
            match by_note.last_mut() {
                Some((path, done)) if *path == finding.path => done.push(what),
                _ => by_note.push((finding.path.as_str(), vec![what])),
            }
        }
        for (path, done) in by_note.iter().take(LISTED_FILES) {
            lines.push(format!("  {path}: {}", done.join(", ")));
        }
        if by_note.len() > LISTED_FILES {
            lines.push(format!("  and {} more", by_note.len() - LISTED_FILES));
        }
    }
    for finding in findings.iter().filter(|f| !f.problem.fixed()) {
        lines.push(format!(
            "{}: {}",
            finding.path,
            finding.problem.describe(false)
        ));
    }
    lines
}

pub fn front_matter_json(findings: &[Finding]) -> Vec<serde_json::Value> {
    findings
        .iter()
        .map(|f| {
            serde_json::json!({
                "path": f.path,
                "problem": f.problem.code(),
                "fixed": f.problem.fixed(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(paths: &[&str]) -> Vec<(String, &'static str)> {
        paths.iter().map(|p| (p.to_string(), "modify")).collect()
    }

    #[test]
    fn changed_files_are_named_when_few_and_left_to_the_count_when_many() {
        assert_eq!(
            lines(&changed(&["a.md", "b.md"]), false),
            ["  written a.md", "  written b.md"]
        );
        assert!(lines(&changed(&["1", "2", "3", "4", "5", "6"]), false).is_empty());
        assert!(lines(&changed(&["a.md"]), true).is_empty());
    }

    #[test]
    fn a_conflict_copy_is_always_pointed_out() {
        let copy = "Plan (conflict 2026-10-11 10-00-00).md";
        assert_eq!(
            lines(&changed(&["Plan.md", copy]), true),
            [format!(
                "Both versions were kept after a conflict; merge and delete the copy: {copy}"
            )]
        );
    }

    #[test]
    fn engine_events_get_plain_names() {
        assert_eq!(event_name("modify"), "written");
        assert_eq!(event_name("remove"), "removed");
    }

    #[test]
    fn the_front_matter_lines_name_each_note_once_with_everything_done_to_it() {
        use crate::normalize::Problem;
        let finding = |path: &str, problem| Finding {
            path: path.to_string(),
            problem,
        };
        let mut findings = vec![
            finding("a.md", Problem::NoId),
            finding("a.md", Problem::StaleModified),
        ];
        findings.extend((0..6).map(|n| finding(&format!("n{n}.md"), Problem::NoId)));
        findings.push(finding("bad.md", Problem::Unreadable("broken".into())));

        let lines = front_matter_lines(&findings);
        assert_eq!(
            lines[0],
            "Updated the front matter of 7 notes, as the app does when it saves one:"
        );
        assert_eq!(lines[1], "  a.md: added id, updated modified");
        assert_eq!(lines[5], "  n3.md: added id");
        assert_eq!(lines[6], "  and 2 more");
        assert_eq!(lines[7], "bad.md: left alone, broken");
    }
}
