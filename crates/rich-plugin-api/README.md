# rs-rich-plugin-api

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/intuituive/mascot/crates/rs-rich-plugin-api.svg" width="96" align="right" alt="Memo the elephant joining two plug connectors">

The plugin contract for [`rs-rich`](https://crates.io/crates/rs-rich), the Rust
port of Python's [`rich`](https://github.com/Textualize/rich).

A plugin is a type that implements [`Plugin`]: it describes itself with
`PluginMetadata` and registers what it adds through a `PluginRegistrar`:

- regex highlighters, applied to printed text;
- code highlighters (`rich::CodeHighlighter`), selectable by name;
- named themes and box styles;
- named source renderers, which turn text (a diagram, a data file) into a
  renderable;
- renderers for Markdown code fences of a given language;
- named text transforms (`TextTransform`), which a host chains into a
  pipeline.
- named interactive components (`PluginComponent`, in the `component`
  module), which an app mounts beside the built-in components of
  `rs-rich-interact`.

This crate depends only on `rs-rich`. A plugin never depends on `rs-rich-ext`,
which is where plugins are hosted. A plugin adding a theme:

```rust
use rich::Theme;
use rich_plugin_api::{Plugin, PluginError, PluginMetadata, PluginRegistrar};

pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata::new("my-plugin", "A theme of my own", "1.0.0")
    }

    fn register(&self, registrar: &mut dyn PluginRegistrar) -> Result<(), PluginError> {
        let theme = Theme::from_styles([("repr.number", "#268bd2")], true)
            .map_err(PluginError::from_error)?;
        registrar.theme("mine", theme);
        Ok(())
    }
}
```

A host built on `rs-rich-ext` adds it with
`ExtensionRegistry::with_defaults().add_plugin(&MyPlugin)?` and installs the
registry on a console (`registry.install(&mut console)`).

Registration is explicit by default. Each plugin declares the
`PLUGIN_API_VERSION` it was built for, and the host refuses a plugin built for
a different one. Two more ways in are opt-in:

- **Linked plugins.** `rich_plugin_api::export_plugin!(MyPlugin);` registers a
  plugin for link-time collection (through `inventory`). A host that calls
  `ExtensionRegistry::with_linked_plugins()` adds every linked plugin, sorted
  by id; a duplicate id is an error.
- **Runtime plugins.** The `abi` module is a small, versioned, text-only ABI
  for plugins loaded from a file: a native library (`export_dylib_plugin!`
  writes its C entry point, with no unsafe code in the plugin) or a sandboxed
  WASM module. They may contribute transforms, highlighters and Markdown fence
  renderers that return markup or ANSI (not components, which keep state);
  the host sanitizes everything they return. Loading is in `rs-rich-ext`, behind its `dylib-plugins` and
  `wasm-plugins` features. See `examples/dylib-plugin` and
  `examples/wasm/shout.wat` in the repository.

A native plugin needs only the ABI: with `default-features = false` (no
`contract` feature) the crate is `abi`, `export_dylib_plugin!` and
`is_valid_name` alone, with no dependencies, so the `cdylib` does not compile
`rs-rich`:

```toml
rs-rich-plugin-api = { version = "0.1", default-features = false }
```

Native plugins run arbitrary code in the host process: load one only if you
would run it as a program.

**Stability.** The crate follows SemVer, and `PLUGIN_API_VERSION` changes
exactly when its major does (it is 2 from 0.1.0). The contract is written
in `rs-rich`'s types, so it follows `rs-rich`'s major: an `rs-rich` major is
a major here too, and so is an `inventory` major (`export_plugin!` needs its
`Collect`). The traits plugins implement stay open, and a method added in a
minor release comes with a default body. The runtime ABI has its own
version and promise, written down in the `abi` module. `#[doc(hidden)]`
items are outside the promise. See the
[plugin guide](https://buchochelliq-labs.github.io/rs-rich-cli/PLUGINS/).
