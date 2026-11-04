//! Notes edited outside the app, by hand or by an agent, can lack what the app writes into every
//! note: front matter, an `id`, a current `modified`. Without an `id` two devices that save the
//! same note each invent their own, and the next sync turns that into a conflict copy; a stale
//! `modified` keeps an edited note low in the app's list. This adds only what is missing, as text
//! edits, so every other key, comment and line of the note stays as written.
//!
//! This is what the app does when it saves a note, done for a note edited outside it. Only notes
//! this vault changed since the last sync are touched: one that sync downloaded matches the
//! record, however new its file time, and is left as it came.

use chrono::{DateTime, Duration, Utc};
use helix_sync::sync::local_notes;
use helix_sync::types::NoteMeta;
use helix_sync::vault::frontmatter::{parse_note, read_fields, serialize_frontmatter};
use helix_sync::vault::operations::replace_file_atomically;
use std::collections::HashSet;
use std::fs;
use std::ops::Range;

/// A `modified` this much older than the file's own time counts as stale.
const SLACK_SECONDS: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NoFrontMatter,
    NoId,
    /// The note was edited after the date in its `modified` line.
    StaleModified,
    /// Left alone: the front matter or the file cannot be edited safely.
    Unreadable(String),
    /// A fix was planned but the file changed meanwhile or could not be written.
    NotWritten(String),
}

impl Problem {
    pub fn code(&self) -> &'static str {
        match self {
            Problem::NoFrontMatter => "no_front_matter",
            Problem::NoId => "no_id",
            Problem::StaleModified => "stale_modified",
            Problem::Unreadable(_) => "unreadable",
            Problem::NotWritten(_) => "not_written",
        }
    }

    /// Whether the note was changed, as opposed to left alone or failed.
    pub fn fixed(&self) -> bool {
        matches!(
            self,
            Problem::NoFrontMatter | Problem::NoId | Problem::StaleModified
        )
    }

    /// For people: what was wrong, or what was done about it when `fixed`.
    pub fn describe(&self, fixed: bool) -> String {
        match (self, fixed) {
            (Problem::NoFrontMatter, true) => "added front matter".to_string(),
            (Problem::NoFrontMatter, false) => "no front matter".to_string(),
            (Problem::NoId, true) => "added id".to_string(),
            (Problem::NoId, false) => "no id".to_string(),
            (Problem::StaleModified, true) => "updated modified".to_string(),
            (Problem::StaleModified, false) => "modified is older than the last edit".to_string(),
            (Problem::Unreadable(why), _) => format!("left alone, {why}"),
            (Problem::NotWritten(why), _) => format!("not fixed, {why}"),
        }
    }
}

/// The file times the app falls back to for a note without its own dates.
pub struct Times {
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
}

pub struct Plan {
    pub problems: Vec<Problem>,
    /// The note with its problems fixed; none when there is nothing to fix.
    pub fixed: Option<String>,
}

fn unreadable(why: impl Into<String>) -> Plan {
    Plan {
        problems: vec![Problem::Unreadable(why.into())],
        fixed: None,
    }
}

/// A line without its line ending.
fn bare(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// Whether the line is a front matter delimiter. The app's parser accepts trailing spaces and
/// tabs after the three dashes, so this does too.
fn is_delimiter(line: &str) -> bool {
    bare(line).trim_end_matches([' ', '\t']) == "---"
}

struct Block {
    /// Where the YAML starts (after the opening `---`) and where the closing `---` line starts.
    yaml: Range<usize>,
    eol: &'static str,
}

fn find_block(raw: &str) -> Result<Option<Block>, String> {
    if raw.starts_with('\u{feff}') {
        return Err("the file starts with a byte-order mark".to_string());
    }
    let mut lines = raw.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return Ok(None);
    };
    if !is_delimiter(first) {
        return Ok(None);
    }
    let eol = if first.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let start = first.len();
    let mut at = start;
    for line in lines {
        if is_delimiter(line) {
            return Ok(Some(Block {
                yaml: start..at,
                eol,
            }));
        }
        at += line.len();
    }
    Err("the front matter is never closed".to_string())
}

/// The line `key: …` at the top level of the front matter, when its value is on that one line.
/// `Err` means the key is there but its value runs over several lines.
fn key_line(raw: &str, block: &Block, key: &str) -> Result<Option<Range<usize>>, ()> {
    let yaml = &raw[block.yaml.clone()];
    let mut at = block.yaml.start;
    let mut lines = yaml.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let range = at..at + line.len();
        at += line.len();
        let named = line
            .strip_prefix(key)
            .is_some_and(|rest| rest.trim_start().starts_with(':'));
        if !named {
            continue;
        }
        // The value goes on if the next line is indented, or is a block sequence item written
        // at the key's own indent (`id:` then `- a`).
        let continues = lines.peek().is_some_and(|next| {
            next.starts_with([' ', '\t'])
                || next.strip_prefix('-').is_some_and(|rest| {
                    rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n'])
                })
        });
        return if continues { Err(()) } else { Ok(Some(range)) };
    }
    Ok(None)
}

/// Whether a `key: value` line has no value, or only a null one, so replacing it loses nothing.
fn value_is_empty(line: &str) -> bool {
    let value = line.split_once(':').map_or("", |(_, value)| value).trim();
    // A comment is not a value.
    let value = if value.starts_with('#') {
        ""
    } else {
        value.split(" #").next().unwrap_or(value).trim()
    };
    matches!(value, "" | "null" | "Null" | "NULL" | "~" | "''" | "\"\"")
}

/// What is wrong with the note, and the note with the fixable problems fixed.
pub fn plan(
    raw: &str,
    filename: &str,
    edited_since_sync: bool,
    times: &Times,
    now: DateTime<Utc>,
    new_id: &str,
) -> Plan {
    let block = match find_block(raw) {
        Ok(block) => block,
        Err(why) => return unreadable(why),
    };
    let Some(block) = block else {
        let meta = NoteMeta {
            id: new_id.to_string(),
            title: parse_note(raw, filename).0.title,
            tags: Vec::new(),
            pinned: false,
            created: times.created,
            modified: times.modified,
        };
        let mut block = serialize_frontmatter(&meta);
        if raw.contains("\r\n") {
            block = block.replace('\n', "\r\n");
        }
        return Plan {
            problems: vec![Problem::NoFrontMatter],
            fixed: Some(format!("{block}{raw}")),
        };
    };
    let (id, modified) = match read_fields(raw) {
        Ok(fields) => fields.map_or((None, None), |f| (f.id, f.modified)),
        Err(why) => return unreadable(why),
    };

    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut problems = Vec::new();
    if id.is_none() {
        // An `id:` with nothing usable after it is replaced: a second `id:` would be a
        // duplicate key, which makes the whole block unreadable.
        match key_line(raw, &block, "id") {
            Ok(Some(line)) if !value_is_empty(&raw[line.clone()]) => {
                return unreadable("its id is not a plain value");
            }
            Ok(Some(line)) => edits.push((line, format!("id: {new_id}{}", block.eol))),
            Ok(None) => edits.push((
                block.yaml.start..block.yaml.start,
                format!("id: {new_id}{}", block.eol),
            )),
            Err(()) => return unreadable("its id spans several lines"),
        }
        problems.push(Problem::NoId);
    }
    let stale = edited_since_sync
        && modified.is_some_and(|m| times.modified - m > Duration::seconds(SLACK_SECONDS));
    if stale {
        match key_line(raw, &block, "modified") {
            Ok(Some(line)) => {
                edits.push((line, format!("modified: {}{}", now.to_rfc3339(), block.eol)));
                problems.push(Problem::StaleModified);
            }
            Ok(None) => {}
            Err(()) => return unreadable("its modified date spans several lines"),
        }
    }
    if edits.is_empty() {
        return Plan {
            problems,
            fixed: None,
        };
    }
    // Back to front, so an edit never shifts the position of one still to come. Where two start
    // at the same place, the one that replaces text goes first and the insertion lands before it.
    edits.sort_by_key(|(range, _)| std::cmp::Reverse((range.start, range.end)));
    let mut text = raw.to_string();
    for (range, replacement) in edits {
        text.replace_range(range, &replacement);
    }
    Plan {
        problems,
        fixed: Some(text),
    }
}

/// What a pass did, or could not do, to one note.
#[derive(Debug, Clone)]
pub struct Finding {
    pub path: String,
    pub problem: Problem,
}

/// Brings the vault's notes that were edited here up to what the app would have saved, and
/// returns what it fixed (the fixable problems) and what it had to leave alone. `identity` and
/// `remote` are the server being synced with and the files it holds.
///
/// A note no sync has recorded, that the server already has, is not touched: the two copies are
/// either the same file, which a rewrite would turn into a conflict, or different ones, which the
/// sync reports as a conflict itself. The rest is the sync's business.
pub fn fix(vault: &str, identity: &str, remote: &HashSet<String>) -> Result<Vec<Finding>, String> {
    let notes = local_notes(vault, identity)?;
    let now = Utc::now();
    let mut findings = Vec::new();

    for note in &notes {
        // Recorded by a sync and unchanged since: it is as the server has it, or as sync wrote it.
        if note.known_to_sync && !note.edited_since_sync {
            continue;
        }
        if !note.known_to_sync && remote.contains(&note.relpath) {
            continue;
        }
        let mut found = |problem| {
            findings.push(Finding {
                path: note.relpath.clone(),
                problem,
            })
        };
        let bytes = match fs::read(&note.path) {
            Ok(bytes) => bytes,
            Err(e) => {
                found(Problem::Unreadable(e.to_string()));
                continue;
            }
        };
        let Ok(raw) = std::str::from_utf8(&bytes) else {
            found(Problem::Unreadable("it is not UTF-8 text".to_string()));
            continue;
        };
        let times = file_times(&note.path);
        let filename = note.relpath.rsplit('/').next().unwrap_or(&note.relpath);
        let plan = plan(
            raw,
            filename,
            note.edited_since_sync,
            &times,
            now,
            &uuid::Uuid::new_v4().to_string(),
        );
        if let Some(fixed) = plan.fixed {
            if let Err(why) = write_if_unchanged(&note.path, &bytes, &fixed) {
                found(Problem::NotWritten(why));
                continue;
            }
        }
        for problem in plan.problems {
            found(problem);
        }
    }
    Ok(findings)
}

fn file_times(path: &std::path::Path) -> Times {
    let metadata = fs::metadata(path).ok();
    let modified = metadata
        .as_ref()
        .and_then(|m| m.modified().ok())
        .map_or_else(Utc::now, DateTime::<Utc>::from);
    let created = metadata
        .as_ref()
        .and_then(|m| m.created().ok())
        .map_or(modified, DateTime::<Utc>::from);
    Times { created, modified }
}

/// Writes `fixed` only if the file still holds exactly `original`; an agent that saved in the
/// meantime keeps its version, and the next sync tries again. The file keeps its modification
/// time: the app orders notes by it, and a fix is not an edit. Left at "now", the next pass
/// would take the fix for an edit and move `modified` forward.
fn write_if_unchanged(path: &std::path::Path, original: &[u8], fixed: &str) -> Result<(), String> {
    match fs::read(path) {
        Ok(current) if current == original => {}
        Ok(_) => return Err("it changed while being checked".to_string()),
        Err(e) => return Err(e.to_string()),
    }
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok();
    replace_file_atomically(path, fixed.as_bytes())?;
    if let Some(modified) = modified {
        // Best effort: a file system that cannot set it just keeps the new time.
        let _ = fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(modified));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn times(modified: &str) -> Times {
        Times {
            created: at("2026-01-01T00:00:00Z"),
            modified: at(modified),
        }
    }

    const NOW: &str = "2026-10-27T12:00:00Z";
    const ID: &str = "11111111-2222-3333-4444-555555555555";

    fn run(raw: &str, edited: bool, file_modified: &str) -> Plan {
        plan(
            raw,
            "My-note.md",
            edited,
            &times(file_modified),
            at(NOW),
            ID,
        )
    }

    fn codes(plan: &Plan) -> Vec<&'static str> {
        plan.problems.iter().map(Problem::code).collect()
    }

    #[test]
    fn a_note_without_front_matter_gets_the_apps_block_and_keeps_every_byte_of_its_text() {
        let raw = "Just some text.\n\n- [ ] task\n";
        let plan = run(raw, false, "2026-10-20T08:00:00Z");
        assert_eq!(codes(&plan), ["no_front_matter"]);
        let fixed = plan.fixed.unwrap();
        assert!(fixed.ends_with(&format!("---\n{raw}")), "{fixed}");
        let (meta, body) = parse_note(&fixed, "My-note.md");
        assert_eq!(meta.id, ID);
        assert_eq!(meta.title, "My note");
        assert_eq!(meta.modified, at("2026-10-20T08:00:00Z"));
        assert_eq!(meta.created, at("2026-01-01T00:00:00Z"));
        assert!(body.contains("- [ ] task"));
    }

    #[test]
    fn an_empty_file_becomes_a_note_with_front_matter() {
        let plan = run("", false, "2026-10-20T08:00:00Z");
        assert_eq!(codes(&plan), ["no_front_matter"]);
        assert!(plan.fixed.unwrap().starts_with("---\nid: "));
    }

    #[test]
    fn a_missing_id_is_added_and_nothing_else_changes() {
        let raw = "---\ntitle: Plan\n# keep me\ntags:\n- work\ncustom: 1\n---\n# Plan\ntext\n";
        let plan = run(raw, false, "2026-10-20T08:00:00Z");
        assert_eq!(codes(&plan), ["no_id"]);
        assert_eq!(
            plan.fixed.unwrap(),
            format!("---\nid: {ID}\ntitle: Plan\n# keep me\ntags:\n- work\ncustom: 1\n---\n# Plan\ntext\n")
        );
    }

    #[test]
    fn an_id_key_with_no_value_is_replaced_not_repeated() {
        let raw = "---\ntitle: Plan\nid:\ntags: []\n---\ntext\n";
        let fixed = run(raw, false, "2026-10-20T08:00:00Z").fixed.unwrap();
        assert_eq!(
            fixed,
            format!("---\ntitle: Plan\nid: {ID}\ntags: []\n---\ntext\n")
        );
        assert_eq!(fixed.matches("id:").count(), 1);
    }

    #[test]
    fn crlf_notes_keep_their_line_endings() {
        let raw = "---\r\ntitle: Plan\r\n---\r\ntext\r\n";
        let fixed = run(raw, false, "2026-10-20T08:00:00Z").fixed.unwrap();
        assert_eq!(
            fixed,
            format!("---\r\nid: {ID}\r\ntitle: Plan\r\n---\r\ntext\r\n")
        );
    }

    #[test]
    fn a_stale_modified_is_updated_only_for_a_note_edited_since_the_last_sync() {
        let raw = format!("---\nid: {ID}\ntitle: P\nmodified: 2026-01-05T10:00:00+00:00\n---\nx\n");
        let edited = run(&raw, true, "2026-10-27T11:59:00Z");
        assert_eq!(codes(&edited), ["stale_modified"]);
        assert_eq!(
            edited.fixed.unwrap(),
            format!(
                "---\nid: {ID}\ntitle: P\nmodified: {}\n---\nx\n",
                at(NOW).to_rfc3339()
            )
        );

        // Downloaded by sync, or never synced: the file time says nothing about an edit.
        assert!(run(&raw, false, "2026-10-27T11:59:00Z").fixed.is_none());
    }

    #[test]
    fn a_modified_close_to_the_file_time_is_not_stale() {
        let raw = format!("---\nid: {ID}\nmodified: 2026-10-27T11:59:59+00:00\n---\nx\n");
        let plan = run(&raw, true, "2026-10-27T12:00:00Z");
        assert!(plan.problems.is_empty() && plan.fixed.is_none());
    }

    #[test]
    fn a_note_without_a_modified_line_is_left_to_the_apps_file_time_fallback() {
        let raw = format!("---\nid: {ID}\ntitle: P\n---\nx\n");
        assert!(run(&raw, true, "2026-10-27T11:59:00Z").fixed.is_none());
    }

    #[test]
    fn both_fixes_apply_together_and_a_second_pass_finds_nothing() {
        let raw = "---\ntitle: P\nmodified: 2026-01-05T10:00:00+00:00\n---\nx\n";
        let first = run(raw, true, "2026-10-27T11:59:00Z");
        assert_eq!(codes(&first), ["no_id", "stale_modified"]);
        let fixed = first.fixed.unwrap();

        // The write moves the file time to about now; the note is still unsynced.
        let second = run(&fixed, true, NOW);
        assert!(second.problems.is_empty(), "{:?}", codes(&second));
    }

    #[test]
    fn front_matter_that_cannot_be_read_is_left_alone() {
        let cases = [
            ("\u{feff}---\ntitle: x\n---\nbody\n", "byte-order"),
            ("---\ntitle: x\nbody without a close\n", "never closed"),
            ("---\ntitle: [unclosed\n---\nbody\n", "not readable"),
            ("---\njust a sentence\n---\nbody\n", "not readable"),
            ("---\nid:\n  - a\n  - b\n---\nbody\n", "spans several lines"),
        ];
        for (raw, expected) in cases {
            let plan = run(raw, true, "2026-10-27T11:59:00Z");
            assert!(plan.fixed.is_none(), "{raw:?}");
            match &plan.problems[..] {
                [Problem::Unreadable(why)] => assert!(why.contains(expected), "{raw:?}: {why}"),
                other => panic!("{raw:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn notes_in_hidden_folders_are_not_notes() {
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().to_str().unwrap();
        for name in [
            ".git/hooks/README.md",
            ".obsidian/plugin.md",
            ".trash/old.md",
            "node_modules/pkg/README.md",
            "assets/readme.md",
            "Work/real.md",
        ] {
            let path = vault.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "plain\n").unwrap();
        }
        let report = fix(root, ID_SERVER, &none()).unwrap();
        assert_eq!(report.len(), 1);
        assert!(
            fs::read_to_string(vault.path().join(".git/hooks/README.md"))
                .unwrap()
                .starts_with("plain")
        );
        assert!(fs::read_to_string(vault.path().join("Work/real.md"))
            .unwrap()
            .starts_with("---\nid: "));
    }

    #[test]
    fn a_missing_id_and_a_stale_modified_on_the_first_line_do_not_overwrite_each_other() {
        let raw = "---\nmodified: 2026-01-05T10:00:00+00:00\ntitle: P\n---\nbody\n";
        let plan = run(raw, true, "2026-10-27T11:59:00Z");
        assert_eq!(codes(&plan), ["no_id", "stale_modified"]);
        assert_eq!(
            plan.fixed.unwrap(),
            format!(
                "---\nid: {ID}\nmodified: {}\ntitle: P\n---\nbody\n",
                at(NOW).to_rfc3339()
            )
        );
    }

    #[test]
    fn front_matter_delimiters_may_end_in_spaces_like_the_apps_parser_allows() {
        let raw = "--- \nid: abc\ntitle: Mine\ntags: [x]\n---\t\nbody\n";
        let plan = run(raw, false, "2026-10-20T08:00:00Z");
        assert!(plan.problems.is_empty(), "{:?}", codes(&plan));
        assert!(plan.fixed.is_none());

        // Without an id it is the existing block that gets the id, not a second block.
        let raw = "--- \ntitle: Mine\n---\nbody\n";
        let fixed = run(raw, false, "2026-10-20T08:00:00Z").fixed.unwrap();
        assert_eq!(fixed, format!("--- \nid: {ID}\ntitle: Mine\n---\nbody\n"));
    }

    #[test]
    fn an_id_that_holds_something_is_never_overwritten_but_an_empty_one_is_filled() {
        for raw in [
            "---\nid: [a, b]\ntitle: T\n---\nx\n",
            "---\nid: {x: 1}\ntitle: T\n---\nx\n",
        ] {
            let plan = run(raw, false, "2026-10-20T08:00:00Z");
            assert!(plan.fixed.is_none(), "{raw:?}");
            assert!(
                matches!(&plan.problems[..], [Problem::Unreadable(why)] if why.contains("not a plain value")),
                "{raw:?}: {:?}",
                plan.problems
            );
        }
        for raw in [
            "---\nid:\ntitle: T\n---\nx\n",
            "---\nid: null\ntitle: T\n---\nx\n",
            "---\nid: ~\ntitle: T\n---\nx\n",
            "---\nid: ''\ntitle: T\n---\nx\n",
            "---\nid:   # to do\ntitle: T\n---\nx\n",
        ] {
            let fixed = run(raw, false, "2026-10-20T08:00:00Z").fixed.unwrap();
            assert_eq!(
                fixed,
                format!("---\nid: {ID}\ntitle: T\n---\nx\n"),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn a_crlf_note_gets_a_crlf_front_matter_block() {
        let fixed = run("one\r\ntwo\r\n", false, "2026-10-20T08:00:00Z")
            .fixed
            .unwrap();
        assert!(fixed.starts_with("---\r\nid: "), "{fixed:?}");
        assert!(!fixed.replace("\r\n", "").contains('\n'), "{fixed:?}");
        assert!(fixed.ends_with("one\r\ntwo\r\n"));
    }

    #[test]
    fn a_block_sequence_value_is_not_mistaken_for_an_empty_id() {
        for raw in [
            "---\nid:\n- a\ntitle: T\n---\nx\n",
            "---\nid:\n  - a\ntitle: T\n---\nx\n",
            "---\nid:\n-\ntitle: T\n---\nx\n",
        ] {
            let plan = run(raw, false, "2026-10-20T08:00:00Z");
            assert!(plan.fixed.is_none(), "{raw:?}");
            assert!(
                matches!(&plan.problems[..], [Problem::Unreadable(why)] if why.contains("spans several lines")),
                "{raw:?}: {:?}",
                plan.problems
            );
        }
    }

    #[test]
    fn a_fix_keeps_the_notes_modification_time_so_a_second_pass_finds_nothing() {
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().to_str().unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86400);
        let write = |name: &str, text: &str| {
            let path = vault.path().join(name);
            fs::write(&path, text).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
            path
        };
        let plain = write("plain.md", "no front matter\n");
        let no_id = write("no_id.md", "---\ntitle: Has no id\n---\ntext\n");

        let first = fix(root, ID_SERVER, &none()).unwrap();
        assert_eq!(first.len(), 2);
        for path in [&plain, &no_id] {
            assert!(fs::read_to_string(path).unwrap().contains("id: "));
            assert_eq!(
                fs::metadata(path).unwrap().modified().unwrap(),
                long_ago,
                "{}",
                path.display()
            );
        }
        // The note without front matter was given the date of its last edit, not today's.
        let raw = fs::read_to_string(&plain).unwrap();
        let expected = DateTime::<Utc>::from(long_ago)
            .format("%Y-%m-%d")
            .to_string();
        assert!(raw.contains(&format!("modified: {expected}")), "{raw}");

        assert!(fix(root, ID_SERVER, &none()).unwrap().is_empty());
    }

    /// The server the tests sync with, and what it holds when it holds nothing.
    const ID_SERVER: &str = "server";

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    /// Records `name` as synced with the content it has now, then lets `edit` change the file.
    fn synced(vault: &std::path::Path, notes: &[(&str, &str)]) {
        use sha2::{Digest, Sha256};
        let files: serde_json::Map<_, _> = notes
            .iter()
            .map(|(name, text)| {
                let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
                (
                    name.to_string(),
                    serde_json::json!({ "local_hash": hash, "remote_etag": "\"e\"", "remote_hash": "" }),
                )
            })
            .collect();
        fs::create_dir_all(vault.join(".helixnotes")).unwrap();
        fs::write(
            vault.join(".helixnotes/sync_state.json"),
            serde_json::json!({ "identity": "server", "files": files }).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn a_note_sync_recorded_and_nobody_edited_is_left_as_it_is_whatever_its_file_time() {
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().to_str().unwrap();
        // As a download leaves it: a stale `modified`, no id, a file time of now.
        let stale = "---\ntitle: P\nmodified: 2026-01-05T10:00:00+00:00\n---\nx\n";
        let plain = "no front matter\n";
        for (name, text) in [("down.md", stale), ("plain.md", plain)] {
            fs::write(vault.path().join(name), text).unwrap();
        }
        synced(vault.path(), &[("down.md", stale), ("plain.md", plain)]);

        assert!(fix(root, ID_SERVER, &none()).unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(vault.path().join("down.md")).unwrap(),
            stale
        );
        assert_eq!(
            fs::read_to_string(vault.path().join("plain.md")).unwrap(),
            plain
        );
    }

    #[test]
    fn a_recorded_note_edited_here_gets_a_current_modified_and_then_is_left_alone() {
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().to_str().unwrap();
        let before =
            format!("---\nid: {ID}\ntitle: P\nmodified: 2026-01-05T10:00:00+00:00\n---\nx\n");
        let edited = before.replace("\nx\n", "\nx, edited\n");
        fs::write(vault.path().join("n.md"), &edited).unwrap();
        synced(vault.path(), &[("n.md", &before)]);

        let found = fix(root, ID_SERVER, &none()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].problem, Problem::StaleModified);
        let after = fs::read_to_string(vault.path().join("n.md")).unwrap();
        assert!(!after.contains("2026-01-05"), "{after}");
        assert!(after.ends_with("x, edited\n"));

        // Sync records the new content; the next pass has nothing to do.
        synced(vault.path(), &[("n.md", &after)]);
        assert!(fix(root, ID_SERVER, &none()).unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(vault.path().join("n.md")).unwrap(),
            after
        );
    }

    #[test]
    fn a_note_sync_has_not_seen_gets_what_is_missing_but_keeps_its_modified_date() {
        // A copied or adopted folder: every file time is fresh, so none says "edited".
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().to_str().unwrap();
        let stale = "---\ntitle: P\nmodified: 2026-01-05T10:00:00+00:00\n---\nx\n";
        fs::write(vault.path().join("copied.md"), stale).unwrap();
        fs::write(vault.path().join("plain.md"), "text\n").unwrap();

        let found = fix(root, ID_SERVER, &none()).unwrap();
        let codes: Vec<_> = found.iter().map(|f| f.problem.code()).collect();
        assert_eq!(codes, ["no_id", "no_front_matter"]);
        let copied = fs::read_to_string(vault.path().join("copied.md")).unwrap();
        assert!(
            copied.contains("modified: 2026-01-05T10:00:00+00:00"),
            "{copied}"
        );
        assert!(copied.starts_with("---\nid: "), "{copied}");
        assert!(fix(root, ID_SERVER, &none()).unwrap().is_empty());
    }

    #[test]
    fn a_note_the_server_already_has_is_left_to_the_sync_even_if_no_sync_recorded_it() {
        // A copied vault, or one after `forget`: the plain file may be the very file the server
        // holds, and giving it an id here would turn the same note into a conflict.
        let vault = tempfile::tempdir().unwrap();
        let root = vault.path().to_str().unwrap();
        fs::write(vault.path().join("shared.md"), "plain\n").unwrap();
        fs::write(vault.path().join("mine.md"), "plain too\n").unwrap();
        let remote = HashSet::from(["shared.md".to_string()]);

        let found = fix(root, ID_SERVER, &remote).unwrap();
        let paths: Vec<_> = found.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["mine.md"]);
        assert_eq!(
            fs::read_to_string(vault.path().join("shared.md")).unwrap(),
            "plain\n"
        );
    }

    #[test]
    fn a_file_that_changes_during_the_scan_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("n.md");
        fs::write(&path, "new text from the agent").unwrap();
        let error =
            write_if_unchanged(&path, b"old text", "---\nid: x\n---\nold text").unwrap_err();
        assert!(error.contains("changed"), "{error}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "new text from the agent"
        );
    }
}
