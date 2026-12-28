# `marketplace.state.json`

`rich plugin` keeps its own state beside the lockfile
(`marketplace.lock.json`), in the plugin directory: `--plugin-dir DIR`,
else `RICH_PLUGIN_DIR`, else `$XDG_DATA_HOME/rich/plugins`
(`~/.local/share/rich/plugins`; `%LOCALAPPDATA%\rich\plugins` on Windows).
Only the `rich` binary writes it. This page is what the file promises,
decided in [#963](https://github.com/buchochelliq-labs/rs-rich-cli/issues/963)
item 7, for the life of rs-rich-cli 1.x, as the lockfile's is promised by
rs-rich-marketplace.

```json
{
  "schema_version": 1,
  "disabled": ["shout"],
  "accepted": {
    "057D5BF5EBC4B734": { "serial": 42, "sha256": "…", "key": "057D5BF5EBC4B734" }
  },
  "marketplaces": {},
  "key_chains": {
    "057D5BF5EBC4B734": [
      { "keys": "{…}", "main_signature": null, "backup_signature": "…" }
    ]
  },
  "yanked": {
    "shout": { "version": "0.2.1", "reason": "…" }
  }
}
```

| key | what it holds |
|---|---|
| `schema_version` | `1` |
| `disabled` | the ids of installed packages that do not load (`rich plugin disable`) |
| `accepted` | the last index accepted under each trust root, by the root's main key id, whatever location served it: the rollback memory, so an older index is refused. `key` (since 0.1.2) is the id of the main key that signed it: once that key is revoked, its serials are not held against the next key's. An entry without it was signed by the newest main key of the chain beside it |
| `marketplaces` | the same, by location, as releases before 0.1.0 kept it; read once and moved to its root |
| `key_chains` | the key generations accepted after each trust root, verified again from the root whenever they are read; each is written as soon as it verifies (since 0.1.2), even when the index after it is refused |
| `yanked` | the yank reason last seen for an installed version |

## Compatibility

- Keys are only added in 1.x. A key this `rich` does not know is kept as
  it was when the file is written back, so running an older `rich plugin
  disable` after a newer `rich` never drops the newer one's data (its
  rollback memory included).
- A `schema_version` higher than 1 is read for what this `rich` knows:
  installed packages still load, and `disable` still applies. Writing it is
  refused ("needs a newer rich"), so `install`, `update`, `remove`,
  `enable` and `disable` need the newer release.
- A file with no `schema_version`, or a lower one, is an error: installed
  packages do not load, and the run says why.

## What loads on every run

- Installed, enabled WASM plugins and micro packs load on every run, each
  file checked against the lockfile first; installed themes load when
  `--theme` selects them. Native plugins never load from the plugin
  directory.
- Whoever can set `RICH_PLUGIN_DIR`, or write your data directory, chooses
  which WASM modules run: they run sandboxed (no imports, fuel and memory
  limits).
- A project's `./rich.toml` never loads code: its `plugins` are ignored.
- A trust root other than the official one is announced on every run, as a
  `rich: note:` line or in the JSON report's `notices`, and `rich doctor`
  names the root in use.
