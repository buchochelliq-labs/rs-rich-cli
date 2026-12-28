### rs-rich-acp: ending an agent that does not read is bounded (0.1.2)

- **`Connection::shutdown` and dropping a connection no longer wait for a
  message being written.** An agent that stopped reading its input held
  them for as long as it ran. The input now closes when that write ends,
  and the agent is ended after the grace as documented.
- **`Workspace::check` refuses a network share or a device no root is on
  before resolving it** (Windows), so naming one contacts no other machine.
- **`controls_execution` lists more files:** a worktree's `.git` file,
  `.husky`, `.devcontainer`, `.cargo`, `.windsurf`, `.clinerules`,
  `.opencode`, `.circleci`, `.gitlab-ci.yml`, `.pre-commit-config.yml`,
  `.devcontainer.json`, `.yarnrc`, `.yarnrc.yml`, `.pnpmfile.cjs`,
  `.cursorrules`, `.windsurfrules` and `CLAUDE.local.md`.
