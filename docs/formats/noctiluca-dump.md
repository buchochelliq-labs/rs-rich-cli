# `noctiluca --dump`

`noctiluca --dump FORMAT ADDRESS` reads a page once, waits until it has
loaded and stayed still for a moment, prints it and exits. This page is
what each format promises, decided in
[#961](https://github.com/buchochelliq-labs/rs-rich-cli/issues/961) item
9, for the life of Noctiluca 1.x.

Every string is page text, cleaned: no control character and no invisible
format character.

## `--dump text`

The page's text, block by block, one block a line: a table's rows with
` | ` between cells, a picture as `[its alt text]`, a control as its name.
Only that it is the page's text is promised, not its layout.

## `--dump ax`

The page's controls, one a line, tab-separated: the role, the name, then
`value=…`, `checked`, `unchecked` or `mixed`, `disabled` and the link, as
each has them.

## `--dump json`

```json
{
  "schema": 1,
  "url": "https://example.com/",
  "title": "Example Domain",
  "truncated": false,
  "blocks": [
    {"kind": "heading", "text": "Example Domain", "quote": false, "rect": [0, 0, 800, 40], "level": 1}
  ],
  "controls": [
    {"role": "link", "name": "More information...", "value": null, "checked": null,
     "disabled": false, "href": "https://iana.org/domains/example", "group": null,
     "options": [], "rect": [24, 160, 140, 18]}
  ],
  "media": [
    {"kind": "image", "alt": "…", "src": "https://…", "rect": [0, 0, 100, 100]}
  ]
}
```

- `schema` is 1. A key may be added in a minor; none is removed or
  changes meaning before `schema` 2.
- `truncated` is true when the page had more than Noctiluca keeps (the
  crate docs' `# Limits`: 20,000 blocks, 20,000 controls, 2,000 media).
- `rect` is `[x, y, width, height]` in CSS pixels of the document.
- **blocks**: `kind` is `heading` (with `level`), `paragraph`, `item`
  (with `depth` and `marker`), `code`, `table` (with `caption` and
  `rows`, a list of rows of cell texts), `media` (with `media`, an index
  into `media`), `control` (with `control`, an index into `controls`),
  `indicator` (with `indicator`, `label`, `value`, `min`, `max` and
  `readout`) or `log` (with `log`, `label` and `entries`). Every block has
  `text`, `quote` and `rect`. New kinds may come in a minor: skip a kind
  you do not know.
- **controls**: `role`, `name`, `value`, `checked` (`on`, `off`, `mixed`
  or null), `disabled`, `href`, `group` (a radio button's), `options` (a
  select's: `label`, `disabled`, `selected`) and `rect`.
- **media**: `kind` (`image`, `video`, `audio`, `canvas`, `svg`, …),
  `alt`, `src`, `rect`, and `text` for a drawing with words of its own.

The keys are pinned by `crates/noctiluca/tests/formats.rs`.
