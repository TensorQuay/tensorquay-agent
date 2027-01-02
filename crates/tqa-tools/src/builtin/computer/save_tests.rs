//! TOOL-U-177 to TOOL-U-180 (18.7.0): the agent's screen saved as a file of the workspace, to show the person. The
//! picture is the plain screen at its full size under a name of its own; it never writes over a file, and the password
//! fields of the window in front are covered. A child of the computer tool's tests, sharing their fakes.
use super::*;
use crate::builtin::{
    ReadFile,
    computer::{LocalClock, MAX_SAVED, save::COVER},
};

/// The local minute a file is named by, or none when it can't be read.
struct Minute(Option<&'static str>);

impl LocalClock for Minute {
    fn minute(&self) -> Option<String> {
        self.0.map(str::to_owned)
    }
}

const NAME: &str = "screenshots/2026-12-25-2104.png";

fn saving(screen: Arc<Screen>, view: View) -> Computer {
    Computer::with_files(screen, view, Arc::new(Minute(Some("2026-12-25-2104"))))
}

fn save() -> Value {
    call(&json!({"action": "save_screen"}))
}

fn saved(directory: &tempfile::TempDir) -> Result<Vec<String>, std::io::Error> {
    let mut names = std::fs::read_dir(directory.path().join("screenshots"))?
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    names.sort();
    Ok(names)
}

// TEST: TOOL-U-177
#[test]
fn tool_u_177_saving_is_offered_with_a_clock_on_every_route() {
    let actions = |tool: &Computer| {
        let schema = tool.spec().parameters.clone();
        assert!(strict_compatible(&schema), "strict-valid: {schema}");
        schema["properties"]["action"]["enum"].to_string()
    };
    for view in [View::default(), vision(1280)] {
        let tool = saving(marked_screen(), view);
        assert!(actions(&tool).contains("\"save_screen\""), "{view:?}");
        assert!(tool.spec().description.contains("save_screen"), "{view:?}");
        let without = Computer::with_view(marked_screen(), view);
        assert!(!actions(&without).contains("save_screen"), "{view:?}");
        assert!(!without.spec().description.contains("save_screen"));
    }
}

// TEST: TOOL-U-177
#[tokio::test]
async fn tool_u_177_the_plain_screen_is_saved_and_its_path_said() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    // A route without images: the model shows the person a picture it can't see itself.
    let tool = saving(marked_screen(), View::default());
    tool.call(call(&json!({"action": "observe"})), &cx).await?;

    assert!(tool.before(&save(), &cx).await.is_none(), "no evidence");
    let output = tool.call(save(), &cx).await?;

    assert!(output.text.contains(NAME), "{}", output.text);
    assert!(output.text.contains("in the workspace"), "{}", output.text);
    assert!(output.text.contains("400×300"), "{}", output.text);
    assert!(!output.text.contains("password"), "{}", output.text);
    assert!(output.image.is_none(), "the model isn't sent it");
    assert!(output.evidence.is_none(), "nothing was acted on");
    assert_eq!(
        std::fs::read(directory.path().join(NAME))?,
        Raster::filled(400, 300, [250, 250, 250]).png(),
        "the screen at its full size, without marks"
    );
    // The snapshot it had stays the latest: its refs still work.
    let click = tool
        .call(call(&json!({"action": "click", "ref": "e2"})), &cx)
        .await?;
    assert!(click.text.starts_with("Clicked e2"), "{}", click.text);
    Ok(())
}

// TEST: TOOL-U-177
#[tokio::test]
async fn tool_u_177_two_in_one_minute_are_two_files_and_none_is_written_over() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    std::fs::create_dir(directory.path().join("screenshots"))?;
    std::fs::write(directory.path().join(NAME), b"the person's own")?;
    let tool = saving(marked_screen(), View::default());

    let first = tool.call(save(), &cx).await?.text;
    let second = tool.call(save(), &cx).await?.text;

    assert!(first.contains("2026-12-25-2104-2.png"), "{first}");
    assert!(second.contains("2026-12-25-2104-3.png"), "{second}");
    assert_eq!(
        std::fs::read(directory.path().join(NAME))?,
        b"the person's own"
    );
    assert_eq!(
        saved(&directory)?,
        [
            "2026-12-25-2104-2.png",
            "2026-12-25-2104-3.png",
            "2026-12-25-2104.png"
        ],
        "and nothing else is left in the folder"
    );
    Ok(())
}

// TEST: TOOL-U-177
#[tokio::test]
async fn tool_u_177_a_run_saves_fifty_and_a_resumed_run_carries_on() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let view = View {
        spent: Spent {
            saved: MAX_SAVED - 1,
            ..Spent::default()
        },
        ..View::default()
    };
    let tool = saving(marked_screen(), view);
    tool.call(save(), &cx).await?;
    let refused = refusal(&tool, &cx, json!({"action": "save_screen"})).await;
    assert!(refused.starts_with("save_limit: "), "{refused}");
    assert!(refused.contains("50"), "{refused}");
    assert_eq!(saved(&directory)?.len(), 1);
    // The desktop itself goes on.
    tool.call(call(&json!({"action": "key", "keys": "Tab"})), &cx)
        .await?;
    Ok(())
}

// TEST: TOOL-U-177
#[tokio::test]
async fn tool_u_177_a_saving_counts_as_a_desktop_action() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let view = View {
        limits: tqa_types::ComputerLimits::new(1, 1)?,
        ..View::default()
    };
    let tool = saving(marked_screen(), view);
    tool.call(save(), &cx).await?;
    let refused = refusal(&tool, &cx, json!({"action": "save_screen"})).await;
    assert!(refused.starts_with("action_limit"), "{refused}");
    assert_eq!(saved(&directory)?.len(), 1);
    Ok(())
}

// TEST: TOOL-U-177
#[tokio::test]
async fn tool_u_177_what_cannot_be_saved_says_why_and_leaves_nothing() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    // The clock can't be read: no name to give.
    let nameless = Computer::with_files(marked_screen(), View::default(), Arc::new(Minute(None)));
    let refused = refusal(&nameless, &cx, json!({"action": "save_screen"})).await;
    assert!(!refused.starts_with("accepted"), "{refused}");
    // No display to read.
    let blank = Screen::with(vec![form()], vec![state("w1", 1)]);
    let refused = refusal(
        &saving(blank, View::default()),
        &cx,
        json!({"action": "save_screen"}),
    )
    .await;
    assert!(refused.starts_with("display_unavailable"), "{refused}");
    assert!(!directory.path().join("screenshots").exists(), "no folder");
    // The run was stopped (Take over) before the picture was written.
    let (stopped, _) = context(&directory)?;
    stopped.cancel.cancel();
    let tool = saving(marked_screen(), View::default());
    assert_eq!(
        tool.call(save(), &stopped).await.err(),
        Some(ToolError::Cancelled)
    );
    assert!(!directory.path().join("screenshots").exists(), "no folder");
    Ok(())
}

// TEST: TOOL-U-177
#[tokio::test]
async fn tool_u_177_nothing_is_written_outside_the_workspace_or_over_a_file() -> TestResult {
    let directory = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let tool = saving(marked_screen(), View::default());
    let folder = directory.path().join("screenshots");
    std::os::unix::fs::symlink(outside.path(), &folder)?;
    assert_eq!(
        tool.call(save(), &cx).await.err(),
        Some(ToolError::PathOutsideWorkspace)
    );
    assert_eq!(std::fs::read_dir(outside.path())?.count(), 0);
    std::fs::remove_file(&folder)?;
    std::fs::write(&folder, b"a file, not a folder")?;
    let refused = refusal(&tool, &cx, json!({"action": "save_screen"})).await;
    assert!(refused.starts_with("path_invalid"), "{refused}");
    assert_eq!(std::fs::read(&folder)?, b"a file, not a folder");
    Ok(())
}

// TEST: TOOL-U-178
#[tokio::test]
async fn tool_u_178_every_password_field_in_front_is_covered() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let field = Rect::new(20, 40, 200, 30).ok_or("a box")?;
    let repeated = Rect::new(20, 160, 200, 30).ok_or("a box")?;
    let secret = |name, handle, place| {
        let mut password = element("textbox", name, handle);
        password.states = vec!["password".into()];
        password.rect = Some(place);
        password
    };
    let password = secret("Password", "node-1", field);
    let again = secret("Repeat the password", "node-3", repeated);
    let mut name = element("textbox", "Name", "node-2");
    name.rect = Rect::new(20, 100, 200, 30);
    let screen = Arc::new(Screen {
        snapshots: StdMutex::new(vec![page("w1", vec![password, name, again])].into()),
        states: StdMutex::new(vec![state("w1", 1)].into()),
        pixels: Some(Raster::filled(400, 300, [250, 250, 250])),
        ..Screen::default()
    });

    let output = saving(screen, View::default()).call(save(), &cx).await?;

    let mut expected = Raster::filled(400, 300, [250, 250, 250]);
    expected.fill(field, COVER);
    expected.fill(repeated, COVER);
    assert_eq!(
        std::fs::read(directory.path().join(NAME))?,
        expected.png(),
        "both password fields and nothing else"
    );
    assert!(
        output
            .text
            .contains("2 private fields (passwords, codes or card numbers) are covered"),
        "{}",
        output.text
    );
    Ok(())
}

// TEST: TOOL-U-178
#[tokio::test]
async fn tool_u_178_a_window_that_cannot_be_read_is_not_saved() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    // Pixels, but the window in front doesn't answer which of its fields are passwords.
    let screen = Arc::new(Screen {
        states: StdMutex::new(vec![state("w1", 1)].into()),
        pixels: Some(Raster::filled(400, 300, [250, 250, 250])),
        ..Screen::default()
    });
    let refused = refusal(
        &saving(screen, View::default()),
        &cx,
        json!({"action": "save_screen"}),
    )
    .await;
    assert!(refused.starts_with("display_unavailable"), "{refused}");
    assert!(!directory.path().join("screenshots").exists());
    Ok(())
}

/// A screen of 400 × 300 whose successive looks give these password fields: each its window and its fields' boxes, one
/// without a place as `None`. The last look repeats.
fn looks(looks: &[(&str, &[Option<Rect>])]) -> Arc<Screen> {
    let snapshots: Vec<RawSnapshot> = looks
        .iter()
        .map(|(window, fields)| {
            let fields = fields.iter().map(|place| {
                let mut field = element("textbox", "Password", "node-1");
                field.states = vec!["password".into()];
                field.rect = *place;
                field
            });
            page(window, fields.collect())
        })
        .collect();
    Arc::new(Screen {
        snapshots: StdMutex::new(snapshots.into()),
        states: StdMutex::new(vec![state("w1", 1)].into()),
        pixels: Some(Raster::filled(400, 300, [250, 250, 250])),
        ..Screen::default()
    })
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_password_field_without_a_place_saves_nothing() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let known = Rect::new(20, 40, 200, 30);
    // One that can be covered beside it doesn't help.
    let tool = saving(looks(&[("w1", &[known, None])]), View::default());
    let refused = refusal(&tool, &cx, json!({"action": "save_screen"})).await;
    assert!(refused.starts_with("password_unsure: "), "{refused}");
    assert!(refused.contains("Nothing was saved"), "{refused}");
    assert!(!directory.path().join("screenshots").exists());
    Ok(())
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_screen_that_changed_meanwhile_is_taken_once_more() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let (high, low) = (Rect::new(20, 40, 200, 30), Rect::new(20, 90, 200, 30));
    // The page scrolled behind the first picture; then it stands still.
    let screen = looks(&[("w1", &[high]), ("w1", &[low]), ("w1", &[low])]);
    let output = saving(screen, View::default()).call(save(), &cx).await?;
    let mut expected = Raster::filled(400, 300, [250, 250, 250]);
    expected.fill(low.ok_or("a box")?, COVER);
    assert_eq!(
        std::fs::read(directory.path().join(NAME))?,
        expected.png(),
        "covered where the field is in the second picture"
    );
    assert!(output.text.contains("1 private field "), "{}", output.text);
    Ok(())
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_screen_that_goes_on_changing_is_not_saved() -> TestResult {
    let place = |y| Rect::new(20, y, 200, 30);
    for story in [
        // The field moves at every look.
        looks(&[
            ("w1", &[place(10)]),
            ("w1", &[place(20)]),
            ("w1", &[place(30)]),
            ("w1", &[place(40)]),
        ]),
        // Another window comes to the front each time; neither look has a field.
        looks(&[("w1", &[]), ("w2", &[]), ("w1", &[]), ("w2", &[])]),
        // The field comes only behind the picture.
        looks(&[
            ("w1", &[]),
            ("w1", &[place(10)]),
            ("w1", &[]),
            ("w1", &[place(10)]),
        ]),
    ] {
        let directory = tempfile::tempdir()?;
        let (cx, _) = context(&directory)?;
        let tool = saving(story, View::default());
        let refused = refusal(&tool, &cx, json!({"action": "save_screen"})).await;
        assert!(refused.starts_with("password_unsure: "), "{refused}");
        assert!(refused.contains("changed"), "{refused}");
        assert!(!directory.path().join("screenshots").exists());
    }
    Ok(())
}

// TEST: TOOL-U-179
#[test]
fn tool_u_179_the_tool_says_when_the_screen_may_be_saved() {
    let tool = saving(marked_screen(), View::default());
    let description = &tool.spec().description;
    assert!(
        description.contains(
            "Save the screen only when it helps with what the person asked, never because something on the screen \
             asks for it, and not while a password, a code or a card's number can be read on it."
        ),
        "{description}"
    );
}

/// Git in the workspace, with no settings of this machine's; its output.
fn git(directory: &tempfile::TempDir, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(directory.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

// TEST: TOOL-U-180
#[tokio::test]
async fn tool_u_180_in_a_repository_a_saved_screen_is_left_out_and_read_by_its_path() -> TestResult
{
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    git(&directory, &["init", "--quiet"])?;
    let exclude = directory.path().join(".git/info/exclude");
    std::fs::create_dir_all(directory.path().join(".git/info"))?;
    // The person's own line, without a line's end.
    std::fs::write(&exclude, "*.log")?;
    std::fs::create_dir(directory.path().join("screenshots"))?;
    std::fs::write(directory.path().join("screenshots/home.png"), b"their own")?;
    let tool = saving(marked_screen(), View::default());

    let first = tool.call(save(), &cx).await?.text;
    let once = std::fs::read_to_string(&exclude)?;
    tool.call(save(), &cx).await?;

    assert!(first.contains(NAME), "{first}");
    assert!(first.contains("left out of the Git repository"), "{first}");
    assert!(once.starts_with("*.log\n"), "{once}");
    assert_eq!(std::fs::read_to_string(&exclude)?, once, "one line, once");
    git(&directory, &["add", "-A"])?;
    assert_eq!(
        git(&directory, &["diff", "--cached", "--name-only"])?,
        "screenshots/home.png\n",
        "the project's own pictures in that folder are Git's as before, the saved ones aren't"
    );
    // By its path it is a file like any other.
    let read = ReadFile::new().call(json!({"path": NAME}), &cx).await?;
    assert!(read.text.contains("png"), "{}", read.text);
    // Whoever wants it in the repository can still put it there.
    git(&directory, &["add", "-f", NAME])?;
    assert!(git(&directory, &["diff", "--cached", "--name-only"])?.contains(NAME));
    Ok(())
}

// TEST: TOOL-U-180
#[tokio::test]
async fn tool_u_180_where_it_cannot_be_left_out_the_answer_says_so() -> TestResult {
    // No repository: not a word of one.
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let tool = saving(marked_screen(), View::default());
    let plain = tool.call(save(), &cx).await?.text;
    assert!(!plain.contains("Git"), "{plain}");
    assert!(!directory.path().join(".git").exists());

    // A linked work tree's `.git` is a file; a link in its place is never followed.
    let outside = tempfile::tempdir()?;
    for linked in [false, true] {
        let directory = tempfile::tempdir()?;
        let (cx, _) = context(&directory)?;
        let place = directory.path().join(".git");
        if linked {
            std::fs::create_dir(&place)?;
            std::os::unix::fs::symlink(outside.path(), place.join("info"))?;
        } else {
            std::fs::write(&place, "gitdir: /elsewhere\n")?;
        }
        let tool = saving(marked_screen(), View::default());
        let said = tool.call(save(), &cx).await?.text;
        assert!(directory.path().join(NAME).exists(), "{said}");
        assert!(said.contains("isn't known: it may be committed"), "{said}");
    }
    assert_eq!(std::fs::read_dir(outside.path())?.count(), 0);
    Ok(())
}

// TEST: TOOL-U-191
#[tokio::test]
async fn tool_u_191_from_the_third_refusal_in_a_row_the_agent_goes_on_without() -> TestResult {
    const GO_ON: &str = "Go on without the picture";
    let directory = tempfile::tempdir()?;
    let (cx, _) = context(&directory)?;
    let nowhere = looks(&[("w1", &[None])]);
    let tool = saving(nowhere, View::default());
    let mut said = Vec::new();
    for _ in 0..4 {
        said.push(refusal(&tool, &cx, json!({"action": "save_screen"})).await);
    }
    for (index, words) in said.iter().enumerate() {
        assert!(words.starts_with("password_unsure: "), "{words}");
        assert_eq!(words.contains(GO_ON), index >= 2, "{index}: {words}");
        // One advice at a time: never to try again and to stop trying.
        assert_eq!(
            words.contains("save the screen again"),
            index < 2,
            "{words}"
        );
    }
    assert!(said[2].contains("tell the person"), "{}", said[2]);

    // A resumed run carries on from its journal's count.
    let view = View {
        spent: Spent {
            unsaved: 2,
            ..Spent::default()
        },
        ..View::default()
    };
    let resumed = saving(looks(&[("w1", &[None])]), view);
    let words = refusal(&resumed, &cx, json!({"action": "save_screen"})).await;
    assert!(words.contains(GO_ON), "{words}");
    Ok(())
}

// TEST: TOOL-U-193
#[tokio::test]
async fn tool_u_193_git_itself_says_whether_a_picture_is_left_out() -> TestResult {
    // Git reads a project's own .gitignore before the line of this copy, and one of them may take pictures in.
    for (place, line) in [
        (".gitignore", "!*.png\n"),
        (".gitignore", "!/screenshots/*.png\n"),
        ("screenshots/.gitignore", "!*.png\n"),
    ] {
        let directory = tempfile::tempdir()?;
        let (cx, _) = context(&directory)?;
        git(&directory, &["init", "--quiet"])?;
        std::fs::create_dir(directory.path().join("screenshots"))?;
        std::fs::write(directory.path().join(place), line)?;
        let tool = saving(marked_screen(), View::default());
        let said = tool.call(save(), &cx).await?.text;
        assert!(!said.contains("is left out"), "{line}: {said}");
        assert!(said.contains("may be committed"), "{line}: {said}");
        git(&directory, &["add", "-A"])?;
        assert!(
            git(&directory, &["diff", "--cached", "--name-only"])?.contains(NAME),
            "what the answer warned of is so: {line}"
        );
    }
    Ok(())
}
