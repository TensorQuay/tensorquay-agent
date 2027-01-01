use super::{Action, Listed, Reply, Request, parse_args, render};

fn args(given: &[&str]) -> Vec<String> {
    given.iter().map(|arg| (*arg).to_owned()).collect()
}

// TEST: RT-I-076
/// Several arguments each reach the watcher's shell whole, as the agent typed them (WEB-E2E-160's kept stack, 13 Dec
/// 2026: `tqa-watch sh -c "while :; do …; done"` ran `sh -c while :; do …` and ended at once on a syntax error).
/// Plain words stay as they are; one argument is the shell's own text, as before.
#[test]
fn rt_i_076_tqa_watch_keeps_each_argument_whole() -> Result<(), Box<dyn std::error::Error>> {
    let command = |given: &[&str]| match parse_args(&args(given)) {
        Ok(Action::Ask(Request::Start { command })) => Ok(command),
        other => Err(format!("{other:?}")),
    };
    assert_eq!(
        command(&["python3", "watch_chat.py", "--every", "5"])?,
        "python3 watch_chat.py --every 5"
    );
    assert_eq!(
        command(&["tail -f log | grep new"])?,
        "tail -f log | grep new"
    );
    let run = command(&["printf", "[%s]", "a b", "it's", "$HOME", "x;y", ""])?;
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(&run)
        .output()?;
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "[a b][it's][$HOME][x;y][]",
        "{run}"
    );
    assert_eq!(
        command(&["sh", "-c", "while :; do echo hi; done"])?,
        "sh -c 'while :; do echo hi; done'"
    );
    Ok(())
}

// TEST: RT-I-076
/// `tqa-watch`'s arguments: a command (quoted or not) starts a watcher; `--list`, `--stop <id>`, nothing or `--help`
/// for the usage; anything else is refused.
#[test]
fn rt_i_076_tqa_watch_reads_its_arguments() {
    let start = |command: &str| {
        Ok(Action::Ask(Request::Start {
            command: command.into(),
        }))
    };
    assert_eq!(
        parse_args(&args(&["python3 watch_chat.py"])),
        start("python3 watch_chat.py")
    );
    assert_eq!(
        parse_args(&args(&["python3", "watch_chat.py"])),
        start("python3 watch_chat.py")
    );
    assert_eq!(
        parse_args(&args(&["--list"])),
        Ok(Action::Ask(Request::List {}))
    );
    assert_eq!(
        parse_args(&args(&["--stop", "w2"])),
        Ok(Action::Ask(Request::Stop { id: "w2".into() }))
    );
    assert_eq!(parse_args(&args(&[])), Ok(Action::Usage));
    assert_eq!(parse_args(&args(&["--help"])), Ok(Action::Usage));
    assert!(parse_args(&args(&["--stop"])).is_err());
    assert!(parse_args(&args(&["--stop", "w1", "w2"])).is_err());
    assert!(parse_args(&args(&["--list", "now"])).is_err());
    assert!(parse_args(&args(&["--every", "5"])).is_err());
}

// TEST: RT-I-076
/// What `tqa-watch` prints: a started watcher's id, that its lines wake the task, its log and how to stop it; the list,
/// or that none runs; a stop; a refusal's reason.
#[test]
fn rt_i_076_tqa_watch_says_what_happened() {
    let start = Request::Start {
        command: "sleep 30".into(),
    };
    let started = render(
        &start,
        &Reply {
            ok: true,
            id: Some("w1".into()),
            log: Some("/tmp/tqa-watch/w1.log".into()),
            ..Reply::default()
        },
    );
    for said in [
        "w1",
        "wakes this task",
        "/tmp/tqa-watch/w1.log",
        "tqa-watch --stop w1",
    ] {
        assert!(started.contains(said), "{said} in {started}");
    }
    // TEST: RT-I-136
    // What makes a watcher deaf or dumb without a word: a saved key that ends with the run, and output held back.
    for said in [
        "A saved key works only while you answer, so this watcher can't use one",
        "Each line must leave at once: many programs hold their output back when it isn't a terminal \
         (grep --line-buffered, sed -u, jq --unbuffered, awk -W interactive, perl $|=1; else stdbuf -oL, or flush after each line)",
    ] {
        assert!(started.contains(said), "{said} in {started}");
    }
    let list = Request::List {};
    let none = Reply {
        ok: true,
        watchers: Some(Vec::new()),
        ..Reply::default()
    };
    assert_eq!(render(&list, &none), "No watcher runs.");
    let one = Reply {
        ok: true,
        watchers: Some(vec![Listed {
            id: "w1".into(),
            command: "sleep 30".into(),
            age_seconds: 125,
        }]),
        ..Reply::default()
    };
    assert_eq!(render(&list, &one), "w1  2m  sleep 30");
    let stop = Request::Stop { id: "w1".into() };
    assert_eq!(
        render(
            &stop,
            &Reply {
                ok: true,
                ..Reply::default()
            }
        ),
        "Watcher w1 stopped."
    );
    let refused = Reply {
        ok: false,
        error: Some("no running watcher has that id".into()),
        ..Reply::default()
    };
    assert_eq!(
        render(&stop, &refused),
        "tqa-watch: no running watcher has that id"
    );
}
