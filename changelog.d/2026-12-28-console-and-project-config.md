### rs-rich-cli: `rich console` cleans records, and a project's config sets less (0.1.2)

- **`rich console` cleans a record before it is matched and shown.** Control
  and bidirectional characters in every string, field names included, are made
  visible, as in `rich log`. A line over 1 MiB is left out with a note on
  standard error, and a line that is not UTF-8 no longer ends the connection.
- **`rich log` shows bidirectional controls in a record's fields too**, not
  only in lines that are no record.
- **A project's `./rich.toml` no longer sets `overwrite = true`,
  `collision = "overwrite"` or `batch_name_template`.** They are ignored with a warning, as `export_html`
  and `export_svg` are; set them in your own config or on the command line.
- **An unknown `highlighter` or `code_theme` in a project's `./rich.toml` is
  ignored with a warning** and your own applies; it used to stop `rich` with
  exit code 2. In your own config it still does, and `rich config validate`
  still refuses it.
