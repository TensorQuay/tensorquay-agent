//! `tqa-watch`: start, list and stop a task's watchers from inside its sandbox (ADR-0042).
use std::process::ExitCode;
use tqa_runtime::watch_protocol::{Action, SOCKET, USAGE, parse_args, render, request};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = match parse_args(&args) {
        Ok(Action::Ask(asked)) => asked,
        Ok(Action::Usage) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            eprintln!("tqa-watch: {why}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match request(SOCKET, &asked) {
        Ok(reply) => {
            let said = render(&asked, &reply);
            if reply.ok {
                println!("{said}");
                ExitCode::SUCCESS
            } else {
                eprintln!("{said}");
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("tqa-watch: {error}");
            ExitCode::FAILURE
        }
    }
}
