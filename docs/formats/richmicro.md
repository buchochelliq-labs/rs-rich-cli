# The `.richmicro` format

A micro asset is an emoji-sized image or animation that sits inline in text
(`Deploying :micro:rocket:`). This page is the format rs-rich-micro reads and
writes: a **package** (one asset) and a **pack** (several). It is a promise
for the life of rs-rich-micro 1.x, decided in
[#955](https://github.com/buchochelliq-labs/rs-rich-cli/issues/955) items 1
to 5 and 16.

The fixtures in `crates/rich-micro/tests/fixtures/formats/v1/` and
`tests/fixtures/builtin/`, and the built-in packs in `crates/rich-micro/builtin/`,
**must load forever** in 1.x (`tests/formats.rs`). They are never regenerated
in a minor release.

## Containers

A package or a pack is either:

- **a directory**, or
- **a zip archive**: `.richmicro`, and also `.zip` inside a layer directory.
  Entries are stored or deflated, nothing else. No encryption, no symbolic
  links, no name twice, and every name is a `/`-separated relative path:
  no absolute path, no `..`, `.` or empty segment, no backslash, colon, NUL
  or control character.

A package holds `manifest.json` at its root. A pack holds `pack.json` at its
root and its packages as folders; a pack *directory* may also hold packages
as `.richmicro` archives. Archives do not nest: inside a pack archive,
packages are folders.

Every file is read as untrusted input, under the [limits](#limits). Nothing
is ever extracted.

## Schema versions

`manifest.json` and `pack.json` share one number, `schema_version`.

- A reader states the versions it reads
  (`rich_micro::package::SCHEMA_VERSIONS`, `1..=1` today). A package or pack
  of another version is refused with `MicroError::UnsupportedSchema`, naming
  what it found and what this release reads.
- **Within a schema, keys are only added**, and they are optional. A reader
  ignores a key it does not know and reports it (`MicroAsset::ignored_keys`,
  `Pack::ignored_keys`, `LoadReport::warnings`; `rich micro add`, `install`
  and every command that loads the registry print a warning), so a newer
  writer's packages still load, and an author's typo is still seen.
- **An unknown value of a known key** (a `kind`, or a `size` larger than this
  reader's 4×2) refuses only that package, with
  `MicroError::NeedsNewerReader`. A pack still loads its other packages.
- Schema 2 will exist only for a change that rule cannot express: a key
  whose meaning changes, or one an older reader must not ignore. A 1.x
  reader reads schema 1 for the life of the major.
- `rich micro create` (`rich_micro::create`) writes the lowest schema that
  expresses the package (`SCHEMA_VERSION`, 1). What it writes in any 1.x
  release reads in 1.0.

The marketplace states a micro pack's schema as `requires.micro_schema`; a
host is compatible with every listing whose schema is in its range
(rs-rich-marketplace's `Host::micro_schemas`).

## `manifest.json`

```json
{
  "schema_version": 1,
  "name": "status/success",
  "alt": "green circle with a white check mark",
  "size": "2x1",
  "kind": "static",
  "fallback": { "emoji": "✅", "text": "OK" },
  "static": "static.png",
  "animation": "animation.gif",
  "aliases": ["ok"],
  "version": "1.0.0",
  "license": "MIT",
  "author": "rs-rich-cli contributors"
}
```

| key | type | required | meaning |
|---|---|---|---|
| `schema_version` | integer | yes | `1` |
| `name` | string | yes | the asset's name: see [Names](#names) |
| `alt` | string | yes | alt text: what screen readers, logs and plain exports show. Not empty after trimming, at most 200 characters, and [plain text](#text) |
| `static` | string | yes | the still image: a path inside the package |
| `size` | string or object | no | the size in cells, `"COLSxROWS"` (`x` or `X`, one to three digits each) or `{"cols": N, "rows": N}` (`rows` defaults to 1). 1 to 4 columns, 1 or 2 rows; `"2x1"` by default |
| `kind` | string | no | `"static"` or `"animated"`. When absent, `animated` if there is an `animation` or `frames`, else `static` |
| `fallback` | object | no | `emoji` and/or `text`: what is shown where no image is drawn. Each is non-empty, fits the asset's columns, and holds no whitespace and nothing but [plain text](#text) |
| `animation` | string | no | a GIF, APNG or WebP animation |
| `frames` | list of strings | no | an animation as still images, in order: see [Frames](#frames) |
| `aliases` | list of strings | no | other names, resolved within the asset's layer |
| `version` | string | no | free [plain text](#text) |
| `license` | string | no | free plain text (an SPDX expression by convention) |
| `author` | string | no | free plain text |

A key of the wrong type, a missing required key and a value outside its
grammar (other than the newer-reader cases above) refuse the package.

### Names

A name is one or more segments of `a`–`z`, `0`–`9`, `_` and `-`, joined by
`/` (`status/success`), at most 128 bytes. Aliases follow the same grammar.

### Images

PNG, APNG, GIF and WebP, recognised by their headers, which are checked
against the limits before anything is decoded. The still image and every
frame are still images; an `animation` moves (a GIF, an APNG or an animated
WebP; a still PNG is refused there). JPEG and other formats are read when
authoring (`rich micro create`), never inside a package. Another format may
be added in a minor release.

Images are decoded only when they are drawn, then read from the package
again and checked again, against the same header rules and limits as when
the package was loaded; a file that changed in between is refused.

### Frames

`frames` lists still images that play in order. **Schema 1 gives frames no
times.** Where an asset is drawn, its `animation` plays, else its still
image is shown, else the first frame; a player that shows the sequence
(intuiTUIve's sprites) shows each frame for 100 ms. `rich micro create`
never writes `frames`. A later 1.x release may add an optional `frame_ms`
key, which older readers ignore.

### Text

Every text field (`alt`, the fallbacks, `version`, `license`, `author`, and
a pack's `description`, `license`, `author` and `version`) is plain text: it
holds no control characters (Unicode Cc: C0, C1 and DEL) and no format
characters (Unicode Cf: the bidirectional controls U+202A–U+202E,
U+2066–U+2069, U+200E, U+200F and U+061C, zero-width spaces and the like).
Emoji keep the format characters they are made of: the zero-width joiner
(U+200D) and the tag characters U+E0020–U+E007F (subdivision flags).
Variation selectors are not format characters and are allowed.

## `pack.json`

```json
{
  "schema_version": 1,
  "name": "status",
  "version": "1.0.0",
  "description": "Status badges",
  "license": "MIT",
  "author": "rs-rich-cli contributors",
  "packages": ["success", "warning.richmicro"]
}
```

| key | type | required | meaning |
|---|---|---|---|
| `schema_version` | integer | yes | `1` |
| `name` | string | yes | the pack's name, a [name](#names) |
| `packages` | list of strings | no | its packages: folders, or (in a pack directory) `.richmicro` archives |
| `version`, `description`, `license`, `author` | string | no | free [plain text](#text) |

One package that fails is reported and the rest load.

## Limits

Packages are refused, not truncated, when they break a limit
(`rich_micro::PackageLimits`). A package within the 1.0 defaults loads under every
1.x default: **limits only grow in a minor release**.

| limit | default | what |
|---|---|---|
| `max_archive_bytes` | 8 MiB | an archive's size on disk |
| `max_file_bytes` | 2 MiB | any one file, uncompressed |
| `max_manifest_bytes` | 64 KiB | `manifest.json` and `pack.json` |
| `max_entries` | 4,096 | entries in one archive |
| `max_total_bytes` | 16 MiB | bytes read from one archive or one directory (a package's or a pack's) in total |
| `max_dimension` | 256 px | width or height of any image |
| `max_frames` | 240 | frames in one asset: its animation's and its sequence's, less one |
| `max_decoded_bytes` | 32 MiB | what one asset takes decoded (RGBA, every frame at canvas size) |
| `max_packages` | 1,024 | packages in one pack |
| `max_layer_packages` | 4,096 | packages and packs read from one layer directory |
| `max_layer_bytes` | 256 MiB | bytes read from one layer directory in total |

`max_dimension` and `max_frames` are not reachable together: a 256×256
animation fits 128 frames in `max_decoded_bytes`.

Drawing decodes an image under a profile of these limits
(`Limits::decode_limits`: `max_dimension`² pixels, `max_decoded_bytes`,
`max_frames`), never more than loading allowed.

## The built-in set

The built-in packs `status`, `dev` and `fun` keep their fifteen names, and
their aliases, in 1.x. Their pixels may change in a minor release, and more
assets may be added.
