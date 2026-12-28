# Files for the rs-rich-marketplace repository

These files belong to
[`buchochelliq-labs/rs-rich-marketplace`](https://github.com/buchochelliq-labs/rs-rich-marketplace),
not to this repository. They are kept here because the session that wrote
them could not push there. Copy them across as they are laid out:

| Here | In rs-rich-marketplace |
|---|---|
| `.github/workflows/sign-index.yml` | `.github/workflows/sign-index.yml` |
| `.github/workflows/check-listings.yml`, `check-scripts.yml` | the same |
| `.github/requirements-signer.txt` (the workflows' Python packages, pinned by hash) | `.github/requirements-signer.txt` |
| `.github/workflows/publish-artifacts.yml`, `stats.yml`, `discussions.yml` | the same |
| `scripts/build_index.py` | `scripts/build_index.py` |
| `scripts/check_artifacts.py`, `scripts/pull_request_files.py`, `scripts/marketplace_common.py` | the same |
| `scripts/add_crate_version.py`, `scripts/test_scripts.py` | the same |
| `scripts/github_api.py`, `publish_releases.py`, `stats.py`, `discussions.py` | the same |
| `scripts/fixtures/` (the script tests' recorded responses and listings; `site/`, the web site's fixture marketplace) | the same |
| `.github/workflows/pages.yml`, `site-check.yml` | the same |
| `rab.yml` (the site's deployment descriptor), `.github/workflows/rab-build.yml` | the same |
| `scripts/build_site.py`, `scripts/check_site.mjs` | the same |
| `site/` (the web site's search page, its script, styles, fonts and their licences) | the same |
| `schemas/stats.schema.json` | the same |
| `.gitattributes`, `.gitignore` | the same |

The marketplace's `official-2` branch holds these files as they are here,
with its listings, its artifacts and a README on submitting a listing.
Change both copies together.

GitHub runs workflows only from a repository's own top-level
`.github/workflows`, so the copy here never runs.

The format, the keys and the signing rules are in
[the marketplace design note](../design/marketplace.md). In short: when a
listing pull request merges to `main`, the workflow validates every
listing with rs-rich-cli's `scripts/validate_marketplace.py`, rebuilds
`index.json` with the serial one higher and a 30-day expiry, signs it with
the main key, checks the signature against the newest `keys/keys-N.json`,
and commits `index.json` and `index.json.minisig` to `main`, pushing with
a short-lived token of the signer's GitHub App. It also runs every Monday, so the index is re-signed before
it expires, and can be run by hand.

`check-listings.yml` checks every pull request, with no secrets and a
read-only token. It runs `main`'s workflow and `main`'s scripts
(`pull_request_target`), in a checkout of `main` into which
`scripts/pull_request_files.py` puts the pull request's `packages/` and
`artifacts/` and nothing else, so a pull request cannot change its own
check: every listing validates; each new or changed version's artifact is downloaded
and its size and SHA-256 checked (a crate's against crates.io's index
checksum; this repository's own `artifacts/` read from the pull request);
a listed version never changes; setting or raising a tier needs a
maintainer's `tier-approved` label; and each new WASM plugin, micro pack and
theme is installed with `rich`, built from rs-rich-cli at
`RS_RICH_CLI_REF`, from a copy of the marketplace signed with a throwaway
key made in the run. It never runs on a push, so the signer's commit does
not start it.

`check-scripts.yml` runs the pull request's own copy of the scripts' tests
(`pull_request`, read-only, no secrets), for a change to the scripts
themselves. Such a change is reviewed by a maintainer and merged before a
listing that needs it: `check-listings.yml` keeps using `main`'s scripts
until then. To try changed checks over every listing first, start
"Check listings" by hand on the maintainer's branch. The pull request that
first brings this version of `check-listings.yml` is not checked by it
(`main` does not have it yet), so if "listings, artifacts and installs" is a
required check, a maintainer merges that one past it, after starting the
workflow by hand on its branch.

Three more workflows need no environment and no secret, only the job's
token:

- `publish-artifacts.yml`, after a merge that touches `packages/`: every
  version hosted as a release asset of the marketplace
  (`releases/download/ID-vVERSION/ID-VERSION.EXT`) gets its release, at
  the merge commit, with the file from `artifacts/ID/` uploaded and read
  back to check its size and SHA-256 (`contents: write`). An existing
  asset is never replaced. Release tags are not covered by main's ruleset
  (it targets the default branch only), so nothing needs a bypass.
- `stats.yml`, nightly and by hand: `stats.json` (download counts and
  ratings, `schemas/stats.schema.json`) committed to the `stats` branch,
  never to main (`contents: write`, `discussions: read`).
- `discussions.yml`, after a merge that touches `packages/` and by hand:
  one discussion per package in the "Reviews" category
  (`discussions: write`).

`check-listings.yml` also refuses, in a listing that is not official, a
reserved id, an id that looks like an official one, and "official" or
"rs-rich" in its name (or "official" in its description), until a
maintainer adds the `name-approved` label. Adding, changing or removing a listing's `recommended`
(★ Recommended) needs a maintainer's `recommended-approved` label, a
separate one from `tier-approved`. No label allows an id `rich` keeps a file
of its own under (`marketplace.lock.json`, `marketplace.state.json`,
`agents.json`).

**What a crate needs of the plugin API.** A crate's listing is written in
listing schema 2, whose `requires.plugin_api` is a Cargo version
requirement on rs-rich-plugin-api (`^0.1.0`); the host matches it against
the rs-rich-plugin-api it is built with. `scripts/add_crate_version.py
packages/ID.json VERSION` works it out from the crate's own dependency on
rs-rich-plugin-api in crates.io's index, never from the version listed
before, and refuses a crate with no such dependency. A listing still in
schema 1 is moved to 2 the first time a version is added, each listed
version's integer becoming the versions it stood for (1 is `^0.0`, 2 is
`^0.1`). Every other kind's listing stays in schema 1, which every `rich`
reads; a `rich` older than schema 2 leaves a crate's schema 2 listing out
of `rich plugin search` with a warning.

The marketplace also has its own web site,
[marketplace.buchochelliq-labs.com](https://marketplace.buchochelliq-labs.com/),
which searches and filters the index in the browser. It is only a viewer:
`rich plugin install` verifies the index's signature. Two workflows look
after it, with no secret:

- `pages.yml`, after a push to main that touches `site/`, the index, its
  signature or `keys/` (the signer's commits included), and by hand:
  `scripts/build_site.py` assembles `site/` with the signed index as
  committed, its signature, `keys/` and each listing as the index signed
  it, and deploys that to each host `rab.yml` names, through the
  [rab](https://github.com/buchochelliq-labs/release-asset-bundle) kit's
  `deploy-site` action: Cloudflare (`marketplace.buchochelliq-labs.com`;
  the `marketplace-deploy` environment holds its API token and account
  id) and GitHub Pages (`pages: write`, `id-token: write`, the
  `github-pages` environment). `rab.yml` also sets each path's cache
  lifetime and the page's headers on Cloudflare; the one-time Cloudflare
  setup is under "Deploying" in the marketplace's own README. The kit
  itself (`.github/rab/`) is not copied here: rab's `release.py install`
  writes it.
- `site-check.yml`, on each pull request that changes the site:
  `scripts/check_site.mjs` tests the page in headless Chromium, against
  the fixture marketplace in `scripts/fixtures/site/` and the site as
  built.

## Installing it

1. **Make the two key pairs** on a machine you trust, offline if you can:

   ```bash
   minisign -G -p main.pub -s main.key       # asks for a password
   minisign -G -p backup.pub -s backup.key   # another password
   ```

   Keep `backup.key` offline and apart from `main.key`. It signs nothing
   but key rotations and never enters GitHub.

2. **Record the public halves.** Write `keys/keys-1.json` in the
   marketplace repository (the ids are the ones `minisign` prints, the
   keys the second line of each `.pub` file):

   ```json
   {
     "schema_version": 1,
     "generation": 1,
     "main": {"id": "…", "public_key": "RW…"},
     "backup": {"id": "…", "public_key": "RW…"}
   }
   ```

   The same file is compiled into rs-rich-marketplace
   (`KeySet::official`, from `crates/rich-marketplace/keys/keys-1.json`)
   since 0.0.23, so `rich plugin` trusts the official marketplace with no
   setting. Generation 1 is the maintainer's pair of 2026-10-26.

3. **Create the protected environment.** In the marketplace repository,
   Settings, Environments, New environment, named `marketplace-signing`:
   - **Required reviewers:** the maintainer. Every signing run waits for
     that approval.
   - **Deployment branches and tags:** selected branches, `main` only.
   - **Environment secrets:**
     - `MARKETPLACE_MINISIGN_KEY`: the whole of `main.key`, as the file
       reads (two lines: the untrusted comment and the encrypted key).
     - `MARKETPLACE_MINISIGN_PASSWORD`: its password.
     - `SIGNER_APP_PRIVATE_KEY`: the signer App's private key (step 4).
     - `SIGNER_APP_CLIENT_ID`: the signer App's client id (step 4). It is a
       secret, like everything the signing job is given: the environment has
       no variables.

   Do not add the secrets at repository level: there, any workflow on any
   branch could read them.

4. **Give the workflow a GitHub App to push to `main`.** The signing job
   reads the repository with the workflow's token (`contents: read`) and
   pushes the signed index with an installation token of a GitHub App,
   which main's ruleset lets bypass it. The token is minted for each run
   by `actions/create-github-app-token`, scoped to this repository and to
   `contents: write`, and revoked when the job ends; the commit is the
   App's bot user's (`<app-slug>[bot]`). In order:

   1. **Create the App.** Your account's (or the organization's)
      Settings, Developer settings, GitHub Apps, New GitHub App:
      - **Name:** say `rs-rich-marketplace-signer`. Its slug names the
        bot user that signs the commits.
      - **Homepage URL:** the marketplace repository.
      - **Webhook:** untick **Active**; the App receives no events.
      - **Repository permissions:** **Contents: Read and write**, and
        nothing else (Metadata: read-only is added by GitHub and cannot
        be removed). No organization or account permissions.
      - **Where can this GitHub App be installed?** Only on this account.
   2. **Make its private key.** On the App's page, Private keys, Generate
      a private key; a `.pem` file downloads. Note the **Client ID** at
      the top of the page.
   3. **Install it on the marketplace repository only.** Install App,
      **Only select repositories**, `rs-rich-marketplace`.
   4. **Add it to the `marketplace-signing` environment** (step 3): the
      client id as the secret `SIGNER_APP_CLIENT_ID`, and the whole of
      the `.pem` file as the secret `SIGNER_APP_PRIVATE_KEY`. Keep a copy
      of the `.pem` in the password manager, then delete the local file.
   5. **Let it bypass main's ruleset.** Settings, Rules, main's ruleset,
      Bypass list, Add bypass: the App, **Always allow**.

   A push with an App's token starts workflows (one by the workflow's own
   token would not), but the signer's commit changes only `index.json`
   and `index.json.minisig`: the signing workflow's push trigger is
   limited to `packages/**` and `keys/**`, and `check-listings.yml` runs
   on pull requests only, so the commit starts neither.

   **Moving from the deploy key** (an installation set up before 0.0.24):
   do steps 4.1 to 4.5, merge the new `sign-index.yml`, run "Sign the
   index" by hand and approve it. Once its commit is on `main`, authored
   by `<app-slug>[bot]`:
   - Settings, Rules, main's ruleset: remove the deploy key from the
     bypass list.
   - Settings, Deploy keys: delete `rs-rich-marketplace-signer`.
   - The `marketplace-signing` environment: delete the secret
     `MARKETPLACE_DEPLOY_KEY`.
   - Delete the deploy key's private half from the password manager.

5. **The validator is pinned in the workflows.** `RS_RICH_CLI_REF` in
   `sign-index.yml` and `check-listings.yml` is the rs-rich-cli commit
   whose `scripts/validate_marketplace.py` and `schemas/marketplace` apply,
   never rs-rich-cli's `main`. The pull request check builds `rich` at the
   same commit. Move it with each release the marketplace serves, by a
   reviewed change to both files. There is no repository variable for it:
   a hand-set one once drifted from the pin and overrode it, so delete
   `RS_RICH_CLI_REF` from the repository's Actions variables if it exists.

   The signing workflow's own supply chain is pinned the same way: its
   actions by full commit SHA (the tag in a comment), and `jsonschema` and
   its dependencies by version and SHA-256 in
   `.github/requirements-signer.txt`, installed with `--require-hashes`.
   `check-listings.yml` and `stats.yml` are pinned like it.
   Update a pin with a reviewed change to those files.

6. **Create the `tier-approved` label** (Issues, Labels). The pull request
   check refuses a listing whose tier is set or raised above `community`
   until a maintainer adds it.

7. **Create the `name-approved` label** too. It lets a pull request
   through the name check (an "unofficial" port, an id that only happens
   to be close to an official one).

8. **Create the `recommended-approved` label** as well, for `recommended`.

9. **For stats and reviews:** enable Discussions (Settings, General,
   Features), create a discussion category named `Reviews` with the
   Announcement format (Discussions, Categories), then run "Review
   discussions" and "Stats" once by hand. Neither step has an API.

10. **Merge the first listings**, the `live-0.0.23` pull request (official
   listings, artifacts, scripts and workflows), once steps 1 to 6 are
   done: the merge touches `packages/`, so it starts the signing workflow.
   (Done: the `live-0.0.23` pull request was merged on 2026-10-26.)
   Approve the run. The first index has serial 1; `rich plugin search`
   then works with no setting.

11. **Turn on Pages:** Settings, Pages, Build and deployment, Source:
   **GitHub Actions**. Then run **Pages** once by hand (Actions, Pages, Run
   workflow); after that it runs on every push to main that changes
   `site/`, the index, its signature or `keys/`.

## Rotating a key

The workflow only signs indexes. A rotation is signed by hand, as the
design note says: write `keys/keys-N+1.json`, sign it with both keys of
generation N (or, for a lost main key, the backup key alone, naming the old
main key in `revoked`), commit the file and its `.main.minisig` and
`.backup.minisig`, then replace `MARKETPLACE_MINISIGN_KEY` and
`MARKETPLACE_MINISIGN_PASSWORD` with the new main key's before the next
run:

```bash
minisign -S -s main.key -m keys-2.json -x keys-2.json.main.minisig \
  -t "rs-rich-marketplace keys generation=2"
minisign -S -s backup.key -m keys-2.json -x keys-2.json.backup.minisig \
  -t "rs-rich-marketplace keys generation=2"
```

The workflow checks each new signature against the newest `keys-N.json`'s
main key, so a run between the commit and the secret change fails rather
than signing with the old key.
