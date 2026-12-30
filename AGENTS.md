# Development rules

These rules apply to every contributor to Gedeon, human or AI agent.

## General

- When something is ambiguous or missing, ask. Do not guess.
- Never put a secret (password, token, private key, `.env` file…) or personal data in the
  repository, issues, PRs, releases or CI logs. Test data is fictitious.
- Without the maintainer's explicit agreement: no force push, no rewriting of pushed history,
  no deletion of data. Deleting an issue branch after its merge is allowed.

## Language

- Code, comments, test names, commit messages, issues, PRs, specifications and development
  documentation are written in English.
- Existing French comments are translated when the code around them is modified. The rest is
  done in dedicated issues.
- User documentation, system administration included, is written in French and in English, in
  `docs/users/`. It is updated in the same PR as the feature, with its illustrations. Both
  languages keep the same outline.
- `CHANGELOG.md` is written in English from 0.0.8 on. Earlier entries are not translated. The
  GitHub release notes are taken from it.
- Interface texts are never hard-coded: they live in the French and English catalogues
  (`frontend/messages/`).

## Project structure

| Path | Content |
| --- | --- |
| `crates/gedeon-core` | Domain logic: documents, storage, sources, AI, backups… |
| `crates/gedeon-server` | `gedeon` binary: web server, worker and command line |
| `crates/gedeon-migrate-mayan` | Migration tool from Mayan EDMS |
| `frontend/` | SvelteKit interface |
| `migrations/` | PostgreSQL migrations (`sqlx`) |
| `docker/`, `compose.yaml`, `config/` | Image, deployment and sample configuration |
| `e2e/` | End-to-end tests (Playwright) and screenshots of the user guide |
| `scripts/` | Tests, checks and installation scripts |
| `tools/` | Standalone development tools, not shipped |
| `docs/`, `docs/users/` | Documentation, user documentation |

Accepted exceptions:

- There is no `src/` directory at the root: the code stays in the directories above.
- `tools/embed-bench` is outside the workspace and stays at version `0.0.0`.
- Advisories ignored by `cargo audit` are justified in `.cargo/audit.toml` and reviewed at each
  release audit.

## Issues and labels

Every change starts with an issue, except security fixes (see below).

- Required labels: `target:X.Y.Z` (the version that must include it) and
  `priority:critical|high|medium|low|information`. An issue labelled `priority:information`
  needs no target.
- Optional labels: `bug`, `security`, `enhancement`, `feature`, `epic` for a batch of issues, and
  the scope (`frontend`, `backend`, `ci`, `docs`, `docker`…).
- `priority:information` issues are left to the maintainer and do not block a release.

## Branches, commits and PRs

- `master` is the published branch, `dev` the development branch, `dev-X.Y.Z` the version in
  progress. `dev-X.Y.Z` is created from `dev`, and its version is then set to `X.Y.Z-dev`.
- `master` and `dev` are protected, for administrators too: changes go through a PR with a green
  CI. Renaming a required CI job (`rust`, `audit`, `frontend`, `e2e`, `lint` and `secrets` in
  `ci.yml`, `static-analysis` in `codeql.yml`) would block every merge.
- Commit subjects and PR titles follow
  [Conventional Commits](https://www.conventionalcommits.org/) and include the issue number, for
  example `feat: add login form (#12)`. This applies to new work: existing history is not
  rewritten.

To handle an issue:

1. create `issue/<number>-<short-description>` from `dev-X.Y.Z`;
2. make the change, with its tests and its documentation;
3. run all the tests;
4. commit, push, and check that the CI is green;
5. open a PR to `dev-X.Y.Z` and check that its CI is green;
6. merge it, then delete the branch, locally and on GitHub.

A red CI is never merged. After 3 failures on the same issue or PR, set it aside, go on with the
next one and report it.

## Tests

"All the tests" means unit, integration and end-to-end tests, linting, static analysis, security
analysis, dependency analysis and secret detection. They must all pass, with no finding of
critical, high or medium severity. The CI (`.github/workflows/ci.yml`, and `codeql.yml` for the
static security analysis, which runs only there) is the reference.
An ignored lint rule is justified next to where it is ignored.

A fix in the logic of `frontend/src/lib/` that needs no component comes with a unit test, in
`frontend/tests/`.

The README explains how to start a development database. From the root of the repository:

```sh
# Versions
./scripts/check-version.sh

# Backend: format, lint, unit and integration tests (they create temporary databases)
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
DATABASE_URL=postgres://gedeon:dev@localhost:55432/gedeon cargo test --locked

# Interface: texts, types, unit tests, build
(cd frontend && pnpm install --frozen-lockfile && pnpm run lint:texts && pnpm run check && pnpm run test && pnpm run build)

# Lint: shell and Python scripts, Dockerfile, workflows (needs Docker), then TypeScript, Svelte
./scripts/lint.sh
(cd frontend && pnpm run lint)
(cd e2e && pnpm install --frozen-lockfile && pnpm run lint)

# Secrets in the commits, whole history (needs Docker)
./scripts/secrets.sh

# Known vulnerabilities in the dependencies
cargo audit
(cd tools/embed-bench && cargo audit)
(cd frontend && pnpm audit)
(cd e2e && pnpm audit)

# User guide: same outline in both languages, valid links and images
python3 scripts/docs-users.py check

# End-to-end tests, on a temporary stack that is destroyed afterwards
./scripts/e2e.sh

# Known vulnerabilities in the image (needs Docker)
./scripts/scan-image.sh gedeon:e2e

# Upgrade of a database created by an earlier version
GEDEON_IMAGE=gedeon:e2e ./scripts/test-upgrade-db.sh
```

## Database migrations

- Never modify a published SQL migration, not even a comment: `sqlx` checks its checksum, and an
  existing instance would refuse to start. French comments in published migrations stay as they
  are.
- Add a new migration instead. Its number must be greater than that of the last one, which may be
  later than today's date.
- The migrations added during a version are merged into a single one before its release (see
  [Releases](#releases)).

## Security

- A vulnerability never gets a public issue. It is reported and handled in a private GitHub
  Security Advisory (see [SECURITY.md](SECURITY.md)), which replaces the issue.
- The fix is prepared in the temporary private fork of the advisory. The CI does not run there:
  run all the tests locally, then check the CI after the merge.
- Commit messages and PR titles do not describe the flaw and carry no issue number.
- The advisory is published only after the release that fixes it.

## Versions

- Versions follow [SemVer 2.0.0](https://semver.org/). `VERSION` is authoritative, with a `-dev`
  suffix during development. `Cargo.toml`, `Cargo.lock`, `frontend/package.json` and
  `e2e/package.json` hold the same version; `scripts/check-version.sh` checks it.
- `compose.yaml`, the README and the guides name the last **published** version. They change only
  when a release is prepared.

## Releases

Publishing is always the maintainer's decision. Once all the issues of `X.Y.Z` are done and the
decision is made:

1. merge the database migrations added since the previous release into a single one (see
   [Consolidating the migrations](#consolidating-the-migrations)). Skip this step if there is at
   most one;
2. audit the quality and security of the whole project. Each finding becomes an issue (or a
   private advisory): critical, high and medium ones target `X.Y.Z`, low ones the next version;
3. handle the issues that target `X.Y.Z`, then start again at step 1, until the audit finds nothing
   new;
4. merge `dev-X.Y.Z` into `dev` with a PR. If its CI fails, fix the problem with an issue, then go
   back to step 1;
5. open and handle an issue that prepares the release in `dev`: `CHANGELOG.md`, version without
   `-dev`, default image in `compose.yaml`, version named in the README and the guides;
6. merge `dev` into `master` with a PR. If its CI fails, fix the problem with an issue, then open the
   PR again, or go back to step 1 if the fix adds a migration;
7. once the CI and CodeQL of `master` are green, tag that commit `vX.Y.Z` and push the tag.
   `release.yml` checks both and the tag, then publishes the image and the GitHub release;
8. check that `wiki.yml`, started by the push to `master`, has published the user documentation in
   the wiki.

### Consolidating the migrations

This is an issue like any other.

- All the migrations added since the previous release become a single one. Migrations published in a
  release or a hotfix are never modified.
- The new migration gives the same schema and makes the same changes to the data as those it
  replaces. Test it on a new installation and on an upgrade from the previous release.
- Test instances that already applied some of the former migrations are corrected, schema and
  migration history, without losing data. Ask the maintainer for the list of these instances, and
  never write their addresses in the repository. Deleting data or resetting an instance needs the
  maintainer's explicit agreement. Production instances are not concerned.

## Hotfixes

A hotfix corrects the published version `X.Y.Z` and is numbered `X.Y.Z+1`. It is also the
maintainer's decision.

1. Open an issue that targets `X.Y.Z+1`, or a private advisory for a vulnerability.
2. Create `dev-X.Y.Z+1` from `master`, not from `dev`, and set its version to `X.Y.Z+1-dev`. If the
   branch already exists, ask the maintainer.
3. Handle the issue as usual, then audit the fix only.
4. Update `CHANGELOG.md`, set the final version, and merge into `master` with a PR.
5. Tag and publish as for a release.
6. Merge `master` into `dev` and into the `dev-*` branches in progress, with PRs. These branches
   keep their own version.
7. Move the other issues that targeted `X.Y.Z+1` to the next version.
