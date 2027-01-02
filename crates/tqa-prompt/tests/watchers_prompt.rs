//! PROMPT-U-031 (prompt version 17, ADR-0042): every task's prompt says how to wait for something outside it: start a
//! watcher with `tqa-watch "<command>"` and end the turn, each line it prints waking the task. It replaces the advice
//! to avoid long-lived background processes, and the prompts the budget bounds (a Minimal task's, an offline
//! Workstation's) stay under 400 words.
use tqa_prompt::{PROMPT_VERSION, WorkspaceFacts, system_prompt};
use tqa_types::{Capability, Environment, NetworkEntry, NetworkSnapshot};

const WATCH: &str = "Background processes stop when a command returns; to wait for something, start tqa-watch \
\"<command>\" and end your turn: each line it prints wakes you.";

#[test]
fn prompt_u_031_every_prompt_says_how_to_wait_with_a_watcher()
-> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(PROMPT_VERSION, 20, "the prompt contract changed");
    let workstation = Environment::new(
        "workstation".into(),
        format!("sha256:{}", "a".repeat(64)),
        vec![
            Capability::Shell,
            Capability::Python,
            Capability::Node,
            Capability::Build,
            Capability::Browser,
            Capability::Data,
        ],
    )?;
    let open_web = NetworkSnapshot {
        allowed: vec![NetworkEntry {
            host: "*".into(),
            ports: vec![80, 443],
        }],
        more: 0,
    };
    let none = NetworkSnapshot::default();
    let minimal = Environment::default();
    let shell_only: &[&str] = &[];
    let tools: &[&str] = &["python3", "python", "node", "npm", "go", "git"];
    for (environment, network, commands, bounded) in [
        (&minimal, &none, shell_only, true),
        (&workstation, &none, tools, true),
        // The open web's search and web-app lines take it past 400 words, as they did before version 17.
        (&workstation, &open_web, tools, false),
    ] {
        let prompt = system_prompt(&WorkspaceFacts {
            root_display: "/workspace",
            os: "Linux",
            environment,
            network,
            commands,
            host_keys: &[],
            today: tqa_prompt::Today {
                date: time::macros::date!(2026 - 12 - 22),
                zone: "Asia/Singapore",
            },
            team_helper: false,
        });
        assert!(prompt.contains(WATCH), "{prompt}");
        assert!(
            !prompt.contains("Avoid long-lived background processes"),
            "{prompt}"
        );
        let words = prompt.split_whitespace().count();
        assert!(!bounded || words < 400, "{words} words");
    }
    Ok(())
}
