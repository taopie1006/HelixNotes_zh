//! Creating a new note file, the way the app does it, so a vault can be started from the command
//! line or by an agent: the same front matter, the same file naming, the same duplicate handling.

use chrono::Utc;
use helix_sync::types::NoteMeta;
use helix_sync::vault::frontmatter;
use helix_sync::vault::operations::{is_hidden, sanitize_filename};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
pub struct CreatedNote {
    pub path: PathBuf,
    /// Forward-slash path inside the vault.
    pub relative_path: String,
    pub id: String,
    pub title: String,
}

/// The most bytes of a title that go into a file name, so `Title 12345.md` stays within the 255
/// bytes most file systems allow, whatever the script.
const MAX_STEM_BYTES: usize = 200;

/// A title as one line: any run of whitespace or control characters (a newline in a title an
/// agent built, a tab) becomes one space.
fn one_line(title: &str) -> String {
    title
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The file name (without `.md`) for a title: what a file name cannot hold is replaced, there is
/// no leading dot (the app hides dot-files, so the note would never show up) and no trailing dot
/// or space, and it is short enough for any file system. Empty when nothing is left.
fn file_stem(title: &str) -> String {
    let stem = sanitize_filename(title);
    let stem = stem.trim_start_matches('.').trim_end_matches(['.', ' ']);
    let mut kept = String::new();
    for c in stem.chars() {
        if kept.len() + c.len_utf8() > MAX_STEM_BYTES {
            break;
        }
        kept.push(c);
    }
    kept.trim_end_matches(['.', ' ']).to_string()
}

/// Writes `Title.md` (or `Title 1.md`, `Title 2.md` when that name is taken) into the vault, or
/// into `notebook`, a folder path inside it that is created when missing. `body` is the text
/// after the front matter; as in the app, text without a heading of its own gets the title as
/// one, and an empty note stays empty.
pub fn create_note(
    vault: &Path,
    notebook: Option<&str>,
    title: &str,
    body: &str,
) -> Result<CreatedNote, String> {
    let title = one_line(title);
    let filename = file_stem(&title);
    if filename.is_empty() {
        return Err("The note needs a title".to_string());
    }
    let vault = fs::canonicalize(vault)
        .map_err(|e| format!("Cannot open vault {}: {e}", vault.display()))?;
    let folder = match notebook {
        Some(notebook) => notebook_folder(&vault, notebook)?,
        None => vault.clone(),
    };

    let now = Utc::now();
    let meta = NoteMeta {
        id: uuid::Uuid::new_v4().to_string(),
        title: title.clone(),
        tags: Vec::new(),
        pinned: false,
        created: now,
        modified: now,
    };
    // The text is the note's body, as in the app. Front matter of its own would end up as text
    // under the app's block, so it is refused rather than half-kept.
    if body
        .lines()
        .next()
        .is_some_and(|first| first.trim_end() == "---")
    {
        return Err(
            "The text starts with front matter. Pass the text without it, or write the note's file yourself at the path `new` prints"
                .to_string(),
        );
    }
    let body = if body.trim().is_empty() { "\n" } else { body };
    let content = frontmatter::update_note_raw(&meta, body);

    // The first free name. Taking it is one step that fails if someone else got there first, so
    // calls running side by side (an agent starting several) each end up with their own file.
    let mut counter = 0;
    let path = loop {
        let name = match counter {
            0 => format!("{filename}.md"),
            n => format!("{filename} {n}.md"),
        };
        let path = folder.join(name);
        match write_new_file(&path, content.as_bytes()) {
            Ok(()) => break path,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && counter < MAX_DUPLICATES => {
                counter += 1;
            }
            Err(e) => return Err(format!("Cannot create {}: {e}", path.display())),
        }
    };

    let relative_path = path
        .strip_prefix(&vault)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/");
    Ok(CreatedNote {
        path,
        relative_path,
        id: meta.id,
        title,
    })
}

const MAX_DUPLICATES: u32 = 10_000;

/// Creates `path` with `bytes`, or fails with `AlreadyExists` and leaves what is there alone.
/// The text is written complete under another name first, so a sync running now never sees half
/// a note, and then linked into place: unlike a rename, a link fails when the name is taken.
fn write_new_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().expect("a note is inside a folder");
    let temporary = folder.join(format!(".helixnotes-new-{}", uuid::Uuid::new_v4()));
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    let linked = fs::hard_link(&temporary, path);
    let _ = fs::remove_file(&temporary);
    match linked {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Ok(()) => Ok(()),
        // A file system without hard links (some network and FAT mounts): still exclusive, but
        // written in place.
        Err(_) => {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            file.write_all(bytes)
        }
    }
}

/// The notebook folder inside the vault, created when missing. Only plain, visible folder names
/// are accepted, never `..`, an absolute path, or one the app hides (`.helixnotes`, `.git`,
/// `node_modules`, ...). The path is followed one folder at a time and each existing one is
/// resolved first, so a link can neither lead the note out of the vault nor make anything be
/// created outside it.
fn notebook_folder(vault: &Path, notebook: &str) -> Result<PathBuf, String> {
    let mut names = Vec::new();
    for component in Path::new(notebook).components() {
        match component {
            Component::Normal(name) => names.push(name),
            Component::CurDir => {}
            _ => return Err(format!("Not a folder inside the vault: {notebook}")),
        }
    }
    if names.is_empty() {
        return Err(format!("Not a folder inside the vault: {notebook}"));
    }
    if let Some(hidden) = names.iter().find(|name| is_hidden(Path::new(name))) {
        return Err(format!(
            "{} is a hidden folder, which the app does not show as a notebook",
            hidden.to_string_lossy()
        ));
    }
    let outside = || format!("{notebook} leads outside the vault");
    let internal = vault.join(".helixnotes");
    let mut current = vault.to_path_buf();
    for name in names {
        let next = current.join(name);
        if let Err(e) = fs::create_dir(&next) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(format!("Cannot create {}: {e}", next.display()));
            }
        }
        // Resolved after it exists, so a link is followed to where it really goes.
        let real = fs::canonicalize(&next).map_err(|e| format!("{}: {e}", next.display()))?;
        if !real.starts_with(vault) || real.starts_with(&internal) {
            return Err(outside());
        }
        if !real.is_dir() {
            return Err(format!("{} is not a folder", real.display()));
        }
        current = real;
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_new_note_has_the_apps_front_matter_and_no_text() {
        let vault = vault();
        let note = create_note(vault.path(), None, "  Weekly plan ", "").unwrap();
        assert_eq!(note.relative_path, "Weekly plan.md");
        assert!(note.path.is_absolute());

        let raw = fs::read_to_string(&note.path).unwrap();
        let (meta, body) = frontmatter::parse_note(&raw, "Weekly plan.md");
        assert_eq!(meta.title, "Weekly plan");
        assert_eq!(meta.id, note.id);
        assert!(!meta.id.is_empty());
        assert!(meta.tags.is_empty());
        assert!(body.trim().is_empty(), "{body:?}");
    }

    #[test]
    fn text_without_a_heading_gets_the_title_as_one() {
        let vault = vault();
        let note = create_note(vault.path(), None, "Idea", "Some text.\n").unwrap();
        let raw = fs::read_to_string(note.path).unwrap();
        assert!(raw.ends_with("# Idea\n\nSome text.\n"), "{raw}");

        let own = create_note(vault.path(), None, "Other", "# My own\n\nText.\n").unwrap();
        let raw = fs::read_to_string(own.path).unwrap();
        assert!(raw.ends_with("---\n# My own\n\nText.\n"), "{raw}");
    }

    #[test]
    fn a_taken_name_gets_a_number_like_the_app_does() {
        let vault = vault();
        let first = create_note(vault.path(), None, "Idea", "").unwrap();
        let second = create_note(vault.path(), None, "Idea", "").unwrap();
        let third = create_note(vault.path(), None, "Idea", "").unwrap();
        assert_eq!(first.relative_path, "Idea.md");
        assert_eq!(second.relative_path, "Idea 1.md");
        assert_eq!(third.relative_path, "Idea 2.md");
        assert_ne!(first.id, second.id);
    }

    #[test]
    fn characters_a_file_name_cannot_hold_become_dashes_but_the_title_stays() {
        let vault = vault();
        let note = create_note(vault.path(), None, "Q3: plan/2026?", "").unwrap();
        assert_eq!(note.relative_path, "Q3- plan-2026-.md");
        assert_eq!(note.title, "Q3: plan/2026?");
    }

    #[test]
    fn a_notebook_is_created_when_missing_and_may_be_nested() {
        let vault = vault();
        let note = create_note(vault.path(), Some("Work/Plans"), "Q4", "").unwrap();
        assert_eq!(note.relative_path, "Work/Plans/Q4.md");
        assert!(vault.path().join("Work/Plans/Q4.md").is_file());
    }

    #[test]
    fn only_a_title_and_a_folder_inside_the_vault_are_accepted() {
        let vault = vault();
        assert!(create_note(vault.path(), None, "   ", "").is_err());
        assert!(create_note(vault.path(), None, "///", "").is_ok()); // dashes, not nothing
        for bad in [
            "..",
            "../out",
            "/etc",
            "a/../../out",
            "",
            ".helixnotes",
            ".HelixNotes/x",
        ] {
            let error = create_note(vault.path(), Some(bad), "x", "").unwrap_err();
            assert!(!error.is_empty(), "{bad}");
        }
        assert!(!vault.path().join(".helixnotes").exists());
        assert!(create_note(&vault.path().join("missing"), None, "x", "").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_cannot_lead_the_note_out_of_the_vault_and_nothing_is_created_beyond_it() {
        let vault = vault();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), vault.path().join("escape")).unwrap();
        for notebook in ["escape", "escape/sub/deeper"] {
            let error = create_note(vault.path(), Some(notebook), "x", "").unwrap_err();
            assert!(error.contains("outside the vault"), "{error}");
        }
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_apps_internal_folder_is_refused() {
        let vault = vault();
        fs::create_dir(vault.path().join(".helixnotes")).unwrap();
        std::os::unix::fs::symlink(vault.path().join(".helixnotes"), vault.path().join("hn"))
            .unwrap();
        let error = create_note(vault.path(), Some("hn"), "Y", "").unwrap_err();
        assert!(error.contains("outside the vault"), "{error}");
        assert_eq!(
            fs::read_dir(vault.path().join(".helixnotes"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn folders_the_app_hides_are_not_notebooks() {
        let vault = vault();
        for hidden in [
            ".git",
            ".obsidian/plugins",
            "node_modules",
            "Work/assets",
            "_attachments",
        ] {
            let error = create_note(vault.path(), Some(hidden), "x", "").unwrap_err();
            assert!(error.contains("hidden folder"), "{hidden}: {error}");
        }
        assert_eq!(fs::read_dir(vault.path()).unwrap().count(), 0);
    }

    #[test]
    fn notes_made_at_the_same_moment_with_one_title_each_get_their_own_file() {
        const CALLS: usize = 24;
        let vault = vault();
        let created: Vec<CreatedNote> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..CALLS)
                .map(|n| {
                    let vault = vault.path();
                    scope.spawn(move || create_note(vault, None, "Idea", &format!("text {n}\n")))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap().unwrap())
                .collect()
        });

        let mut names: Vec<_> = created.iter().map(|n| n.relative_path.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), CALLS, "two calls were given the same file");
        let on_disk: Vec<_> = fs::read_dir(vault.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(on_disk.len(), CALLS, "{on_disk:?}");
        // Every note holds what its own caller wrote, and no leftover temporary files remain.
        for note in &created {
            assert!(fs::read_to_string(&note.path).unwrap().contains("text "));
        }
        assert!(
            on_disk.iter().all(|name| name.ends_with(".md")),
            "{on_disk:?}"
        );
    }

    #[test]
    fn a_title_with_a_newline_or_other_control_characters_makes_a_clean_one_line_note() {
        let vault = vault();
        let note = create_note(vault.path(), None, "Multi\nline\ttitle\r\n  here", "").unwrap();
        assert_eq!(note.relative_path, "Multi line title here.md");
        assert_eq!(note.title, "Multi line title here");
        let raw = fs::read_to_string(&note.path).unwrap();
        assert!(raw.contains("title: Multi line title here\n"), "{raw}");
        let name = note
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(!name.chars().any(char::is_control), "{name:?}");
    }

    #[test]
    fn a_leading_dot_would_hide_the_note_so_it_is_dropped_from_the_file_name_only() {
        let vault = vault();
        let note = create_note(vault.path(), None, ".NET notes", "").unwrap();
        assert_eq!(note.relative_path, "NET notes.md");
        assert_eq!(note.title, ".NET notes", "the title keeps its dot");
        assert!(create_note(vault.path(), None, "...", "").is_err());
        assert!(create_note(vault.path(), None, " . ", "").is_err());
    }

    #[test]
    fn a_trailing_dot_or_space_and_a_huge_title_still_make_a_valid_file_name() {
        let vault = vault();
        let note = create_note(vault.path(), None, "Plan. ", "").unwrap();
        assert_eq!(note.relative_path, "Plan.md");
        let long = "word ".repeat(200);
        let note = create_note(vault.path(), None, &long, "").unwrap();
        assert!(note.path.file_name().unwrap().len() <= 255);
        assert!(note.path.is_file());
        // Three bytes a character: cut by bytes, and never in the middle of one.
        let note = create_note(vault.path(), None, &"雪".repeat(300), "").unwrap();
        assert!(note.path.file_name().unwrap().len() <= 255);
        assert!(note.path.is_file());
    }

    #[test]
    fn a_body_that_starts_with_front_matter_is_refused_and_nothing_is_written() {
        let vault = vault();
        for body in [
            "---\nid: mine\n---\n# Body\n",
            "---\nnever closed\n",
            "--- \nx\n",
        ] {
            let error = create_note(vault.path(), None, "x", body).unwrap_err();
            assert!(error.contains("front matter"), "{body:?}: {error}");
        }
        assert_eq!(fs::read_dir(vault.path()).unwrap().count(), 0);
        // A horizontal rule later in the text is just text.
        assert!(create_note(vault.path(), None, "y", "intro\n\n---\n\nmore\n").is_ok());
    }

    #[test]
    fn creating_a_note_never_overwrites_one_that_is_there() {
        let vault = vault();
        fs::write(vault.path().join("Idea.md"), "precious").unwrap();
        let note = create_note(vault.path(), None, "Idea", "").unwrap();
        assert_eq!(note.relative_path, "Idea 1.md");
        assert_eq!(
            fs::read_to_string(vault.path().join("Idea.md")).unwrap(),
            "precious"
        );
    }
}
