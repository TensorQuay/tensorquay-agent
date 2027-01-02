//! PROMPT-U-033 (an agent dated a sale made today 9 July, on 22 Dec 2026): the prompt says today's date in the person's time zone, or in
//! UTC when none is known. It is the last line, so a provider's prompt cache loses only the end, once a day.
//! PROMPT-U-035: on a Desktop the prompt names the browser that is there, and that no other is needed.
//! PROMPT-U-036: every prompt says how an answer shows a file, and that a picture drawn again gets a new name.
use tqa_prompt::{Today, WorkspaceFacts, system_prompt};
use tqa_types::{Capability, Environment, NetworkEntry, NetworkSnapshot};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn environment(
    name: &str,
    capabilities: Vec<Capability>,
) -> Result<Environment, Box<dyn std::error::Error>> {
    Ok(Environment::new(
        name.into(),
        format!("sha256:{}", "a".repeat(64)),
        capabilities,
    )?)
}

fn every_capability() -> Vec<Capability> {
    vec![
        Capability::Shell,
        Capability::Python,
        Capability::Node,
        Capability::Build,
        Capability::Browser,
        Capability::Data,
    ]
}

fn open_web() -> NetworkSnapshot {
    NetworkSnapshot {
        allowed: vec![NetworkEntry {
            host: "*".into(),
            ports: vec![80, 443],
        }],
        more: 0,
    }
}

fn render(environment: &Environment, network: &NetworkSnapshot, today: Today<'_>) -> String {
    system_prompt(&WorkspaceFacts {
        root_display: "/workspace",
        os: "Linux",
        environment,
        network,
        commands: &["python3", "python", "node", "npm", "go", "git"],
        host_keys: &[],
        today,
        team_helper: false,
    })
}

const BROWSER_LINE: &str = "Browser: the desktop's own browser is Chromium. It opens what Chrome opens, so use it, \
call it Chromium, and don't install another browser.\n";

// TEST: PROMPT-U-033
#[test]
fn prompt_u_033_today_is_the_last_line_in_every_environment() -> TestResult {
    let singapore = Today {
        date: time::macros::date!(2026 - 12 - 22),
        zone: "Asia/Singapore",
    };
    let utc = Today {
        date: time::macros::date!(2027 - 01 - 01),
        zone: "UTC",
    };
    let mut desktop = every_capability();
    desktop.push(Capability::Desktop);
    for environment in [
        Environment::default(),
        environment("workstation", every_capability())?,
        environment("desktop", desktop)?,
    ] {
        for network in [NetworkSnapshot::default(), open_web()] {
            let prompt = render(&environment, &network, singapore);
            assert_eq!(
                prompt.lines().last(),
                Some("Today is Tuesday, 22 December 2026 (Asia/Singapore)."),
                "{}",
                environment.template
            );
            assert_eq!(prompt.matches("Today is").count(), 1);
            // Another day changes that line and nothing before it.
            let later = render(&environment, &network, utc);
            assert_eq!(
                later.lines().last(),
                Some("Today is Friday, 1 January 2027 (UTC).")
            );
            assert_eq!(
                later.rsplit_once("Today is").map(|parts| parts.0),
                prompt.rsplit_once("Today is").map(|parts| parts.0)
            );
        }
    }
    Ok(())
}

// TEST: PROMPT-U-035
#[test]
fn prompt_u_035_only_a_desktop_names_its_browser() -> TestResult {
    let today = Today {
        date: time::macros::date!(2026 - 12 - 22),
        zone: "UTC",
    };
    let mut capabilities = every_capability();
    let workstation = environment("workstation", capabilities.clone())?;
    capabilities.push(Capability::Desktop);
    let desktop = environment("desktop", capabilities)?;
    for (network, budget) in [(NetworkSnapshot::default(), 430), (open_web(), 510)] {
        let without = render(&workstation, &network, today);
        assert!(!without.contains("Browser:"), "{without}");
        let with = render(&desktop, &network, today);
        assert_eq!(with.matches(BROWSER_LINE).count(), 1, "{with}");
        // It must not say that another browser can't start: some do (measured on 18.5.2's Desktop).
        assert!(!with.contains("can't start"));
        let words = with.split_whitespace().count();
        assert!(words < budget, "{words} words");
    }
    Ok(())
}

// TEST: PROMPT-U-036
#[test]
fn prompt_u_036_every_prompt_says_how_an_answer_shows_a_file() -> TestResult {
    const SHOWN: &str = "The person sees files your answer names: put a picture on its own line as \
`![what it shows](path)` and other files as `[name](path)`, once the file is there. A shown picture, drawn again, \
gets a new name.";
    let today = Today {
        date: time::macros::date!(2026 - 12 - 22),
        zone: "UTC",
    };
    let mut desktop = every_capability();
    desktop.push(Capability::Desktop);
    for environment in [
        Environment::default(),
        environment("workstation", every_capability())?,
        environment("desktop", desktop)?,
    ] {
        for network in [NetworkSnapshot::default(), open_web()] {
            let prompt = render(&environment, &network, today);
            assert_eq!(prompt.matches(SHOWN).count(), 1, "{prompt}");
        }
    }
    Ok(())
}
