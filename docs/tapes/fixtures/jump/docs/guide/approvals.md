# Approval queues

Nothing is published until every item in its queue is approved. An item is
a package, a page or a picture that changed.

## The approval screen

The queue is on the left and the item on the right. `y` approves the item,
`n` rejects it and asks for a reason, `s` leaves it for later.

## Screenshot approvals

A changed picture is shown beside the one before it. Approve the new one to
keep it, or reject it to keep the old.

## Approval rules

```toml
[approval]
packages = 2      # two people
pages = 1
pictures = 1
```

## Answer from a script

`harbour approve --from answers.jsonl` reads the answers from a file, one
JSON object a line, and stops at an item it has no answer for.
