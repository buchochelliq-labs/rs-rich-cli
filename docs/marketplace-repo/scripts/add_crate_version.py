#!/usr/bin/env python3
"""Add a crates.io version to a crate's listing.

    python3 scripts/add_crate_version.py packages/mermaid.json 0.0.9
    python3 scripts/add_crate_version.py packages/dot.json 0.0.6 --published 2026-10-27

The crate is the listing's `crate.name`. The version must be on crates.io
and not yanked there. Its `.crate` file is downloaded from static.crates.io,
and its SHA-256 must equal the checksum crates.io's index records (the one
Cargo writes to Cargo.lock); the hash and size go in the listing.

The new version's `requires.plugin_api` is worked out, never copied: it is
the version requirement that crates.io's index records for the crate's own
normal dependency on rs-rich-plugin-api (`^0.1.0`, say). A crate with no
such dependency is refused. The listing is written in listing schema 2,
where `plugin_api` is that requirement; a schema 1 listing is moved to 2,
each listed version's integer becoming the crate versions it stood for
(1 is `^0.0`, 2 is `^0.1`, `N` from 3 is `^(N - 2)`).

The new version's `capabilities` and `permissions` are the newest listed
version's (`--like VERSION` picks another), so check them when the crate's
plugin changed. The listing is written back newest first, as `rich plugin
publish` writes one; validate it with rs-rich-cli's
scripts/validate_marketplace.py before opening the pull request.

Only the standard library is needed.
"""

from __future__ import annotations

import argparse
import copy
import datetime
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import marketplace_common as common  # noqa: E402


class Refused(Exception):
    pass


# The crate a crate plugin builds against, and the listing schema whose
# `plugin_api` is a requirement on it.
PLUGIN_API_CRATE = "rs-rich-plugin-api"
LISTING_SCHEMA = 2


def plugin_api_requirement(record: dict) -> str:
    """The requirement on rs-rich-plugin-api in a crates.io index record:
    its normal (not dev or build) dependency, under any key it is renamed
    to. Refused when there is none."""
    found = [
        dep.get("req") for dep in record.get("deps", [])
        if (dep.get("package") or dep.get("name")) == PLUGIN_API_CRATE
        and dep.get("kind", "normal") == "normal"
    ]
    if not found or not all(isinstance(req, str) and req for req in found):
        raise Refused(f"{record.get('name')} {record.get('vers')} has no dependency on "
                      f"{PLUGIN_API_CRATE} in crates.io's index, so what it needs of the plugin "
                      "API cannot be worked out")
    if len(set(found)) > 1:
        raise Refused(f"{record.get('name')} {record.get('vers')} depends on {PLUGIN_API_CRATE} "
                      f"more than once ({', '.join(sorted(set(found)))})")
    return found[0]


def number_as_requirement(number: int) -> str:
    """Schema 1's integer `plugin_api` as the requirement it stood for."""
    if not isinstance(number, int) or isinstance(number, bool) or number < 1:
        raise Refused(f"plugin_api {number!r} is not a schema 1 plugin API number")
    return {1: "^0.0", 2: "^0.1"}.get(number, f"^{number - 2}")


def to_schema_2(listing: dict) -> None:
    """Move a crate's schema 1 listing to schema 2, in place."""
    if listing.get("schema_version") == LISTING_SCHEMA:
        return
    if listing.get("schema_version") != 1:
        raise Refused(f"{listing.get('id')}: listing schema {listing.get('schema_version')!r} "
                      "is not one this script reads")
    for entry in listing["versions"]:
        requires = entry.get("requires", {})
        if "plugin_api" in requires:
            requires["plugin_api"] = number_as_requirement(requires["plugin_api"])
    listing["schema_version"] = LISTING_SCHEMA


def add_version(listing: dict, version: str, *, published: str, like: str | None = None,
                fetcher=common.fetch) -> dict:
    """The new version's entry, added to `listing` in place (newest first).
    The listing is moved to schema 2 if it is not there already."""
    if listing.get("kind") != "crate":
        raise Refused(f"{listing.get('id')} is a {listing.get('kind')}, not a crate")
    name = listing["crate"]["name"]
    common.semver_key(version)
    versions = listing["versions"]
    if any(v["version"] == version for v in versions):
        raise Refused(f"{listing['id']} already lists {version}; a listed version never changes")
    if like is not None:
        template = next((v for v in versions if v["version"] == like), None)
        if template is None:
            raise Refused(f"--like {like}: not listed")
    else:
        template = next((v for v in versions if not v.get("yanked")), None)
        if template is None:
            raise Refused("no listed version to copy capabilities and permissions from; "
                          "pass --like")

    record = common.crate_index_entry(name, version, fetcher)
    if record.get("yanked"):
        raise Refused(f"{name} {version} is yanked on crates.io")
    url = common.crate_url(name, version)
    data = fetcher(url)
    digest = common.sha256(data)
    if digest != record.get("cksum"):
        raise Refused(f"{url} hashes to {digest}, but crates.io's index says {record.get('cksum')}")

    requirement = plugin_api_requirement(record)

    to_schema_2(listing)
    entry = {
        "version": version,
        "published": published,
        "requires": {"plugin_api": requirement},
        "artifact": {"url": url, "sha256": digest, "size": len(data)},
        "capabilities": copy.deepcopy(template["capabilities"]),
        "permissions": copy.deepcopy(template["permissions"]),
    }
    versions.append(entry)
    versions.sort(key=lambda v: common.semver_key(v["version"]), reverse=True)
    return entry


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("listing", type=Path, help="packages/ID.json, a crate's listing")
    parser.add_argument("version", help="the crates.io version to add")
    parser.add_argument("--published", default=datetime.datetime.now(datetime.timezone.utc)
                        .strftime("%Y-%m-%d"), help="the listing date (default: today, UTC)")
    parser.add_argument("--like", help="copy capabilities and permissions from this listed "
                        "version (default: the newest not yanked)")
    parser.add_argument("--dry-run", action="store_true", help="print the entry, write nothing")
    args = parser.parse_args(argv)

    listing = json.loads(args.listing.read_bytes())
    try:
        entry = add_version(listing, args.version, published=args.published, like=args.like)
    except (Refused, LookupError, ValueError, OSError) as error:
        print(f"add_crate_version: {error}", file=sys.stderr)
        return 1
    if not args.dry_run:
        args.listing.write_text(common.dump_listing(listing), encoding="utf-8")
    print(f"{listing['id']} {entry['version']}: {entry['artifact']['url']}\n"
          f"  sha256 {entry['artifact']['sha256']}, {entry['artifact']['size']} bytes, "
          f"rs-rich-plugin-api {entry['requires']['plugin_api']}"
          + (" (dry run, nothing written)" if args.dry_run else f"; wrote {args.listing}"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
