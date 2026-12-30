//! Test-only external planner fixture for the agent integration tests.
//!
//! Reads a WOR planner prompt from stdin and prints a JSON plan. Special goal
//! markers let tests exercise failure, fallback, timeout and invalid-plan
//! handling without depending on an LLM or a shell.

use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let mut prompt = String::new();
    if let Err(err) = io::stdin().read_to_string(&mut prompt) {
        eprintln!("fixture planner could not read stdin: {err}");
        return ExitCode::from(64);
    }
    if prompt.trim().is_empty() {
        eprintln!("fixture planner received no prompt");
        return ExitCode::from(64);
    }
    for expected in ["Available capabilities:", "- math.evaluate:", "User goal:"] {
        if !prompt.contains(expected) {
            eprintln!("prompt is missing expected section: {expected}");
            return ExitCode::from(65);
        }
    }

    let goal = prompt
        .rsplit("User goal:")
        .next()
        .unwrap_or("")
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .to_string();

    if goal.contains("fixture-fail") {
        eprintln!("fixture planner failed on purpose");
        return ExitCode::from(2);
    }
    if goal.contains("fixture-garbage") {
        println!("I am sorry, I cannot produce JSON today.");
        return ExitCode::SUCCESS;
    }
    if goal.contains("fixture-unavailable") {
        println!(r#"{{"steps":[{{"capability":"fixture.nope","input":{{}}}}]}}"#);
        return ExitCode::SUCCESS;
    }
    if goal.contains("fixture-empty") {
        println!(r#"{{"steps":[]}}"#);
        return ExitCode::SUCCESS;
    }
    if goal.contains("fixture-not-object") {
        println!(r#"{{"steps":[{{"capability":"math.evaluate","input":["1 + 1"]}}]}}"#);
        return ExitCode::SUCCESS;
    }
    if goal.contains("fixture-timeout") {
        std::thread::sleep(Duration::from_secs(3));
        println!(
            r#"{{"steps":[{{"capability":"math.evaluate","input":{{"expression":"1 + 1"}}}}]}}"#
        );
        return ExitCode::SUCCESS;
    }
    if goal.contains("fixture-with-memory") {
        if !prompt.contains("Recent conversation:") || !prompt.contains("fixture-memory-marker") {
            eprintln!("prompt did not include the recent conversation");
            return ExitCode::from(66);
        }
        println!(
            r#"{{"steps":[{{"capability":"astro.moon","input":{{"date":"2024-04-08"}},"description":"fixture remembered moon"}}]}}"#
        );
        return ExitCode::SUCCESS;
    }
    if goal.contains("fixture-args") {
        let args: Vec<String> = std::env::args().collect();
        if !args.iter().any(|arg| arg == "--fixture-arg") || !args.iter().any(|arg| arg == "value")
        {
            eprintln!("missing configured planner arguments: {args:?}");
            return ExitCode::from(67);
        }
        println!(
            r#"{{"steps":[{{"capability":"math.evaluate","input":{{"expression":"2 + 2"}},"description":"fixture args"}}]}}"#
        );
        return ExitCode::SUCCESS;
    }

    // Default plan: a two-step plan with a math and an astrology step.
    println!(
        "{}{}",
        "Here is your plan:\n",
        r#"{"steps":[{"capability":"math.evaluate","input":{"expression":"6 * 7"},"description":"fixture math"},{"capability":"astro.moon","input":{"date":"2024-04-08"},"description":"fixture moon"}]}"#
    );
    let _ = io::stdout().flush();
    ExitCode::SUCCESS
}
