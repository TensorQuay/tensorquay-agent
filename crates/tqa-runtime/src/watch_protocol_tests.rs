use super::{Action, Listed, Reply, Request, parse_args, render};

fn args(given: &[&str]) -> Vec<String> {
    given.iter().map(|arg| (*arg).to_owned()).collect()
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
