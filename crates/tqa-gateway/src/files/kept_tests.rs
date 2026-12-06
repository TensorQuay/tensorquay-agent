//! GW-I-409/410: the kept uploads' ledger, the names a kept upload avoids, their order, and the aliases followed.
use super::*;
use std::fs;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn stored(name: &str, size: u64) -> UploadedFile {
    UploadedFile {
        path: format!("uploads/{name}"),
        name: name.to_owned(),
        size,
    }
}

#[test]
fn gw_i_410_attachments_follow_only_their_aliases() {
    let aliases = BTreeMap::from([("data.csv".to_owned(), "data-2.csv".to_owned())]);
    let mut attachments = vec![
        "uploads/data.csv".to_owned(),
        "uploads/other.csv".to_owned(),
        "reports/data.csv".to_owned(),
    ];
    assert_eq!(follow(&mut attachments, &aliases), ["data.csv"]);
    assert_eq!(
        attachments,
        [
            "uploads/data-2.csv",
            "uploads/other.csv",
            "reports/data.csv"
        ]
    );
}

#[test]
fn gw_i_410_a_delivered_message_uses_its_aliases_up() {
    let mut ledger = Ledger::default();
    ledger
        .aliases
        .insert("data.csv".into(), ("data-2.csv".into(), 100));
    ledger
        .aliases
        .insert("plan.md".into(), ("plan-2.md".into(), 100));
    let mut first = vec!["uploads/data.csv".to_owned()];
    assert!(ledger.follow_once(&mut first));
    assert_eq!(first, ["uploads/data-2.csv"]);
    // The next message naming `data.csv` means the file under that name now; an alias no message used stays.
    let mut later = vec!["uploads/data.csv".to_owned()];
    assert!(!ledger.follow_once(&mut later));
    assert_eq!(later, ["uploads/data.csv"]);
    assert_eq!(
        ledger.followed(),
        BTreeMap::from([("plan.md".into(), "plan-2.md".into())])
    );
}

#[test]
fn gw_i_410_the_ledger_records_what_was_stored_and_forgets_old_aliases() {
    let mut ledger = Ledger::default();
    ledger
        .aliases
        .insert("a.txt".into(), ("a-2.txt".into(), 100));
    ledger
        .aliases
        .insert("b.txt".into(), ("b-2.txt".into(), 100 + ALIAS_SECONDS));
    // Seven days on, the first alias goes; the second is younger.
    assert!(ledger.forget_old(100 + ALIAS_SECONDS));
    assert_eq!(
        ledger.followed(),
        BTreeMap::from([("b.txt".into(), "b-2.txt".into())])
    );
    assert!(!ledger.forget_old(100 + ALIAS_SECONDS));
    // A stored file replaces the listing, and a name stored now no longer names an older file.
    ledger.stored(BTreeMap::from([("old.bin".into(), 5)]), &stored("b.txt", 7));
    assert_eq!(
        ledger.held,
        BTreeMap::from([("old.bin".into(), 5), ("b.txt".into(), 7)])
    );
    assert!(ledger.followed().is_empty());
}

#[test]
fn gw_i_409_a_ledger_is_replaced_whole_and_an_unreadable_one_starts_again() -> Result {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join(LEDGER);
    assert!(Ledger::read(&path).held.is_empty(), "none yet is empty");
    let mut ledger = Ledger::default();
    ledger.held.insert("x.csv".into(), 3);
    ledger.write(&path)?;
    assert_eq!(Ledger::read(&path).held, ledger.held);
    assert!(
        !path.with_extension("json.new").exists(),
        "nothing left beside it"
    );
    fs::write(&path, b"{not json")?;
    assert!(Ledger::read(&path).held.is_empty());
    Ok(())
}

#[test]
fn gw_i_409_kept_names_avoid_the_snapshot_the_ledger_and_the_aliases() -> Result {
    let storage = tempfile::tempdir()?;
    let workspace = Uuid::now_v7();
    let snapshot = Uuid::now_v7();
    let record = |size| tqa_tools::workspace_tree::manifest::Record {
        size,
        stamp: (0, 0, 0, 0, 0),
        hash: None,
        text: false,
        copied: false,
    };
    let manifest = super::super::changes::manifest::Manifest {
        files: BTreeMap::from([
            ("uploads/report.pdf".into(), record(10)),
            ("uploads/nested/deep.txt".into(), record(1)),
            ("notes.txt".into(), record(2)),
        ]),
        truncated: false,
    };
    store::Place::new(storage.path(), workspace).write(snapshot, &manifest)?;
    let directory = storage.path().join("staged").join(workspace.to_string());
    fs::create_dir_all(&directory)?;
    let mut ledger = Ledger::default();
    ledger.held.insert("report.pdf".into(), 12);
    ledger.held.insert("data.csv".into(), 4);
    ledger
        .aliases
        .insert("plan.md".into(), ("plan-2.md".into(), now()));
    ledger.write(&directory.join(LEDGER))?;
    let known = known(storage.path(), workspace, Some(snapshot), &directory);
    // Only `uploads/`'s own files; the ledger's size is the later one; an aliased name is taken but holds nothing.
    assert_eq!(
        known,
        BTreeMap::from([
            ("data.csv".into(), 4),
            ("plan.md".into(), 0),
            ("report.pdf".into(), 12),
        ])
    );
    // A snapshot that can't be read leaves the ledger.
    assert_eq!(
        known_without_snapshot(storage.path(), workspace, &directory).len(),
        3
    );
    Ok(())
}

fn known_without_snapshot(root: &Path, workspace: Uuid, directory: &Path) -> BTreeMap<String, u64> {
    known(root, workspace, Some(Uuid::now_v7()), directory)
}

#[test]
fn gw_i_410_kept_uploads_go_oldest_first_and_a_left_temporary_is_swept() -> Result {
    let directory = tempfile::tempdir()?;
    let uploads = directory.path().join(DIRECTORY);
    fs::create_dir(&uploads)?;
    let at = |name: &str, seconds: i64| -> std::io::Result<()> {
        let path = uploads.join(name);
        fs::write(&path, name)?;
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds.unsigned_abs());
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(time)
    };
    at("later.txt", 2_000)?;
    at("b-first.txt", 1_000)?;
    at("a-first.txt", 1_000)?;
    at(".hidden", 500)?;
    at(&format!("{TEMPORARY_PREFIX}left"), 500)?;
    fs::create_dir(uploads.join("folder"))?;
    let names: Vec<String> = listed(directory.path())?
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["a-first.txt", "b-first.txt", "later.txt"]);
    sweep(directory.path())?;
    assert!(!uploads.join(format!("{TEMPORARY_PREFIX}left")).exists());
    assert!(
        uploads.join(".hidden").exists(),
        "only an upload's temporary is swept"
    );
    // None kept yet: nothing listed, nothing swept.
    let empty = tempfile::tempdir()?;
    assert!(listed(empty.path())?.is_empty());
    sweep(empty.path())?;
    Ok(())
}
