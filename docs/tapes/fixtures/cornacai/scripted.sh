#!/bin/sh
# The workspace of Cornacai's tapes that run the scripted agent
# (crates/cornacai/tests/agents/scripted_agent.py), in the directory the
# tape runs in: a small project in `project/`, the agent beside it, and
# empty configuration and state directories.
# Usage: scripted.sh REPO
set -e
repo="$1"
mkdir -p project/src project/docs config state
printf 'fn main() {\n    println!("Hello");\n}\n' > project/src/main.rs
i=1
: > project/src/lib.rs
while [ "$i" -le 40 ]; do
    echo "line $i" >> project/src/lib.rs
    i=$((i + 1))
done
printf 'SECRET=1\n' > project/.env
printf '# Notes\n' > project/docs/notes.md
printf '# Greeter\n' > project/README.md
printf '# Plan\n\n1. Greet by the name given on the command line.\n2. Say how to run it in README.md.\n' > project/PLAN.md
cp "$repo/crates/cornacai/tests/agents/scripted_agent.py" agent.py
