# Threads

What may be shared between threads, and when the GIL is released. These rules
hold on every supported CPython, including the free-threaded build (3.14t),
which runs `rs_rich` with no GIL at all. `crates/rich-py/tests/test_threads.py`
checks each row, and the `python` workflow runs the whole test suite on 3.14t.

| Objects | Rule |
|---|---|
| `Console` | Use it from any thread. Each print writes all its output before another thread's print on the same console writes, so prints never interleave ([Console: threads](console.md#threads)). |
| Frozen classes: `Style`, `Color`, `Segment`, boxes, progress columns, the `ext` and `art` value types, … | Immutable: share them freely. |
| Mutable classes: `Text`, `Table`, `Panel`, `Tree`, `Layout`, … | Pass them between threads, but do not change one from two threads at once. As in Rich, nothing locks them; unlike Rich, a change racing with another use raises `RuntimeError` (PyO3's borrow check) instead of leaving the object half changed. |
| `rs_rich.tui` objects (apps, signals, nodes, contexts) and `rs_rich.ext.surface` objects | They belong to the thread that made them: intuiTUIve runs each app on one thread. Using one from another thread raises `RuntimeError`. Use `spawn` or a proxy to reach an app from another thread ([Terminal apps](tui.md)). |
| A render hook's items | Print them on any thread, whatever collected them. |

## The GIL

On a CPython with a GIL, `rs_rich` releases it while Rust works without
Python objects: decoding and diffing images, laying out diagrams, running the
command line, waiting for the terminal or for a key, and waiting for another
thread's print to finish. It keeps it during a print, because a print calls
back into Python (`__rich_console__`, `__rich__`, highlighters, render hooks,
plugins).

Neither is a promise about speed, only about correctness: a future release may
release the GIL in more places, or fewer.

## Free-threaded Python

`rs_rich._native` declares that it is safe without the GIL (PyO3's
`gil_used = false`), so a free-threaded interpreter keeps the GIL off when it
imports it. A `cp314t` wheel is published for every platform the abi3 wheel
covers; the abi3 wheel does not install on a free-threaded interpreter.
Free-threaded 3.15 and later build from the sdist until a wheel is published
for them.

The rules above are the same with or without the GIL. Your own code is not
made thread-safe by them: a `__rich_console__` that changes shared state needs
its own lock on a free-threaded interpreter, as any Python code does.
