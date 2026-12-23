//! A host program: it hands a plan to a coding agent, with Cornacai as the
//! screen, and checks the result itself.
//!
//! ```sh
//! cargo run -p cornacai --example plan_host -- \
//!     PLAN.md README.md "cargo run -- Ada" --mode default -- claude-agent-acp
//! ```
//!
//! The agent is asked to carry out `PLAN.md`. When a turn of the host's
//! ends, the host looks for the text in the file: found, it closes the
//! app; not found, it asks for it, three times at most. The person still
//! answers every permission prompt and reviews every write, and can type
//! prompts of their own: those turns are left alone.

use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use cornacai::{Ended, Launch, Next, Options, app};

const USAGE: &str = "usage: plan_host PLAN FILE TEXT [--mode ID] -- AGENT COMMAND…";

/// How often the host asks again before it leaves the rest to the person.
const ASKS: usize = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(split) = args.iter().position(|a| a == "--") else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let agent = &args[split + 1..];
    let (plan, file, text, mode) = match &args[..split] {
        [plan, file, text] => (plan, file, text, None),
        [plan, file, text, flag, mode] if flag == "--mode" => (plan, file, text, Some(mode)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if agent.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    match run(plan, file, text, mode, agent) {
        Ok(true) => {
            println!("Done: {file} has `{text}`.");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("Not done: {file} does not have `{text}`.");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("plan_host: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the job; whether the host's check passed.
fn run(
    plan: &str,
    file: &str,
    text: &str,
    mode: Option<&String>,
    agent: &[String],
) -> Result<bool, Box<dyn std::error::Error>> {
    let workspace = std::env::current_dir()?;
    let path = workspace.join(file);
    let done = Arc::new(Mutex::new(false));

    let passed = done.clone();
    let (file, text) = (file.to_string(), text.to_string());
    let mut asks = 0;
    let mut options = Options::new(Launch::command(agent.to_vec()), &workspace)
        .first_prompt(format!("Carry out the plan in {plan}."))
        .on_turn_end(move |turn| {
            // The person's own turns, and one that did not end normally,
            // are theirs to go on from.
            let normal = matches!(&turn.ended, Ended::Stopped(why) if why == "end_turn");
            if !turn.from_host || !normal {
                return Next::Wait;
            }
            // The host's own check: what the agent said is not proof. It
            // runs on the app's thread, so it is quick.
            if std::fs::read_to_string(&path).is_ok_and(|have| have.contains(&text)) {
                *passed.lock().unwrap() = true;
                return Next::Quit;
            }
            if asks == ASKS {
                return Next::Wait;
            }
            asks += 1;
            Next::Prompt(format!(
                "I checked: {file} does not have `{text}`. Please add it."
            ))
        });
    if let Some(mode) = mode {
        options = options.start_mode(mode);
    }

    let (app, _handle) = app(options);
    app.run()?;
    let done = *done.lock().unwrap();
    Ok(done)
}
