### Cornacai: a host program gives the first prompt and learns how turns end (0.1.2)

Issue #1045. A program that already knows what it wants from an agent can now use
Cornacai as the screen for that one job. All of it is opt-in: with none of
the options set, nothing is sent until the person sends it. Tests over
`Launch::replay` in `crates/cornacai/tests/app.rs`.

- **`Options::first_prompt(text)`** sends the host's prompt once, as soon
  as the first session is open, shown in the conversation as the host's.
  A sign-in or a restart (Ctrl+R) before it went does not lose it; once
  gone it is never sent again. On the command line: `--prompt-file FILE`,
  read before anything starts.
- **`Options::on_turn_end(|turn| …)`** tells the host how each turn ended
  (`TurnEnd`: the session, `Ended::Stopped(reason)`, `Ended::Failed(why)`
  or `Ended::AgentGone(why)`, the agent's last message, and whether the
  prompt was the host's). It answers with `Next::Wait`,
  `Next::Prompt(text)` for a follow-up in the same session, or
  `Next::Quit` to close the app.
- **`Options::start_mode(id)`** sets the first session's mode before
  anything of the host's goes. If the agent does not offer it or refuses
  it, the person is told why and nothing of the host's is sent.
- **The permission model is unchanged.** The host cannot answer a
  permission prompt, a review, a command prompt or a sign-in.
- **An example and its recording:** `crates/cornacai/examples/plan_host.rs`
  hands over a plan and checks the result itself; the tape is
  `docs/tapes/cornacai-host.tape`.
