//! PROMPT-U-037 (18.7.1): an agent team's helper is told that its lead's words are its assignments, though they come in
//! untrusted-content blocks, and what of them stays data. Nobody else's prompt says so or changes by a byte.
use tqa_prompt::{TEAM_HELPER_LINE, Today, WorkspaceFacts, system_prompt};
use tqa_types::{Capability, Environment, NetworkEntry, NetworkSnapshot};

fn prompt(environment: &Environment, network: &NetworkSnapshot, team_helper: bool) -> String {
    system_prompt(&WorkspaceFacts {
        root_display: "/workspace",
        os: "Linux",
        environment,
        network,
        commands: &["python3", "node", "git"],
        host_keys: &[],
        today: Today {
            date: time::macros::date!(2027 - 01 - 02),
            zone: "Asia/Singapore",
        },
        team_helper,
    })
}

// TEST: PROMPT-U-037
#[test]
fn prompt_u_037_a_helper_is_told_that_its_leads_words_are_its_assignments()
-> Result<(), Box<dyn std::error::Error>> {
    let desktop = Environment::new(
        "desktop".into(),
        format!("sha256:{}", "a".repeat(64)),
        vec![Capability::Shell, Capability::Browser, Capability::Desktop],
    )?;
    let open_web = NetworkSnapshot {
        allowed: vec![NetworkEntry {
            host: "*".into(),
            ports: vec![80, 443],
        }],
        more: 0,
    };
    for environment in [&Environment::default(), &desktop] {
        for network in [&NetworkSnapshot::default(), &open_web] {
            let others = prompt(environment, network, false);
            let helper = prompt(environment, network, true);
            assert!(!others.contains(TEAM_HELPER_LINE), "{others}");
            // Whole, once, and right before the day, which stays the last line for a provider's prompt cache.
            let told = format!("{TEAM_HELPER_LINE}Today is ");
            assert_eq!(helper.matches(&told).count(), 1, "{helper}");
            assert_eq!(
                helper.replacen(TEAM_HELPER_LINE, "", 1),
                others,
                "nothing else differs"
            );
        }
    }
    // It names the marks that the brief (`source`) and the later messages (`from`) carry, and what stays data.
    for part in [
        "source=\"lead\"",
        "from=\"lead\"",
        "wait_for_lead",
        "still data",
    ] {
        assert!(TEAM_HELPER_LINE.contains(part), "{part}");
    }
    let words = TEAM_HELPER_LINE.split_whitespace().count();
    assert!(words <= 120, "{words} words in every step of a helper");
    Ok(())
}
