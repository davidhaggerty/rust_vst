# Fresh repository cutover

**Decision: do not publish the current Git history.** This is an operator runbook, not an executed migration. Do not push from the archive checkout, move a released tag, or import old objects into the new repository.

## Why a fresh repository

The pre-release baseline had 261 commits reachable from local refs. Both author and committer dates span February 6 to November 29, 2026 in Pacific time. Both date fields have 115 violations of the half-open interval `[06:00, 15:00)` in `America/Los_Angeles`:

| PT hour | 06 | 07 | 08 | 09 | 10 | 11 | 12 | 13 | 14 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Author | 32 | 34 | 15 | 9 | 11 | 0 | 1 | 3 | 10 |
| Committer | 32 | 34 | 15 | 9 | 11 | 0 | 1 | 3 | 10 |

Use the IANA zone, not a fixed PST offset. The same checks apply to every future commit (including merges, squash commits, and bot commits) that becomes reachable from any published ref. Schedule such operations from 15:00 to before 06:00 PT; choose a verified out-of-window timestamp for locally prepared commits if necessary. GitHub-generated commits take their committer time from GitHub, not your local shell.

## 1. Freeze the archive checkout

1. Stop concurrent edits. Review and preserve all in-progress changes on `chore/pre-release-audit`. Commit the reviewed release candidate there; if you need to set work aside first, stash it including untracked files, then apply and commit the intended snapshot before importing. A stash is not the release candidate. Do not include ignored local material.
2. Verify a clean checkout (`git status --short --untracked-files=all`), and record `git rev-parse HEAD` and `git rev-parse HEAD^{tree}` **privately**. Save the archive's refs and release inventory privately. If the current branch exists only locally, retain that checkout and a private backup before changing GitHub settings.
3. Preserve old releases and tags in the archive. Do not mirror-push, rewrite history, or transfer any old refs or release assets into the new repository. Check whether GitHub will allow changing visibility and whether existing forks, clones, or cached copies will remain accessible; making the original private does not retract copies.

Run the date audit in both checkouts. Git renders each date in Pacific time; `awk` filters the forbidden hours without printing commit subjects:

```sh
for field in ad cd; do
  TZ=America/Los_Angeles git log --all --pretty="%h %$field" \
    --date=format-local:'%Y-%m-%d %H:%M:%S' |
    awk '{split($3,t,":"); if (t[1]>=6 && t[1]<15) print}'
done
```

Only the **fresh** history must return no rows. Fetch and audit archive refs you intend to preserve before cutover; the baseline above refers to local refs at audit time.

## 2. Prepare and verify the import locally

Run these commands in Bash from the frozen checkout. Use the same shell throughout; stop at any error. `checkout-index` reads the verified clean index and copies tracked paths, including dotfiles and executable modes, without any Git objects, config, or remotes.

```bash
set -euo pipefail
old=$(git rev-parse --show-toplevel)
cd "$old"
test -z "$(git status --porcelain --untracked-files=all)"
old_head=$(git rev-parse HEAD)
old_tree=$(git rev-parse "$old_head^{tree}")
# No submodule gitlinks or tracked paths matching current ignore rules.
git ls-files --stage | awk '$1==160000 {print $4; bad=1} END {exit bad}'
test -z "$(git ls-files -ci --exclude-standard)"
# Check exclusions even if the ignore rules are later changed.
test -z "$(git ls-files -- target/ dist/ docs/scratch/ .scratch/ .oxagent/ \
  ':(glob)**/target/**' ':(glob)**/dist/**' \
  ':(glob)**/.env' ':(glob)**/.env.*' .env '.env.*')"
new=$(mktemp -d "${TMPDIR%/}/rust-vst-import.XXXXXXXX")
git checkout-index --all --prefix="$new/"
cd "$new"
git init -b main
# Configure the intended public Git author identity before committing.
git var GIT_AUTHOR_IDENT >/dev/null
git add --all
```

Before committing, inspect the staged file list, workflow configuration, and repository metadata. Scan the old reachable history **locally** as well as the import. These example commands print candidate filenames or commit IDs only, never matches or patch contents. Review the candidates privately; variable names and generic placeholders are expected, actual values are not. Use an approved local scanner with redaction and inspect binary assets and attachments separately; these regexes are not proof of absence. For any real credential exposure, stop the cutover and rotate it before proceeding.

```bash
pattern='APPLE_ID|APPLE_TEAM_ID|MACOS_SIGN_IDENTITY|Developer ID Application:|Apple Development:|gh[pousr]_[[:alnum:]_]+|github_pat_[[:alnum:]_]+|BEGIN [A-Z ]*PRIVATE KEY|[A-Z0-9]{10}|(token|password|secret)[[:space:]]*[:=]'
git grep --cached -I -l -i -E "$pattern" -- . || test "$?" -eq 1
git -C "$old" log --all --format=%h -i -G "$pattern"
git ls-files
```

Run the release checks from the clean import (`cargo fmt --all -- --check`, `cargo test --locked --workspace --all-targets`, `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`, `cargo build --locked --release`, `./scripts/gen_catalog.sh --check`). CI is manual (`gh workflow run ci.yml`), so a push does not start a run; dispatch it once on the imported `main` if you want a hosted result on record. If the tree needs a correction, prefer making it in the frozen release candidate and repeating export. The clean import has no historic Git tags: a legacy-version link, if deliberately retained, must not point at a missing ref in the public repo.

Import outside the restricted hours. If working in-window, the following uses 05:59:00 PT on the current date with the correct seasonal offset. The date check after commit is mandatory; it catches hooks or tooling overriding either timestamp.

```bash
stamp=$(TZ=America/Los_Angeles date -j -f '%H:%M:%S' '05:59:00' '+%Y-%m-%dT%H:%M:%S%z')
GIT_AUTHOR_DATE="$stamp" GIT_COMMITTER_DATE="$stamp" git commit -m 'Import release candidate'
new_head=$(git rev-parse HEAD)
for field in ad cd; do
  TZ=America/Los_Angeles git log --all --pretty="%h %$field" \
    --date=format-local:'%Y-%m-%d %H:%M:%S' |
    awk '{split($3,t,":"); if (t[1]>=6 && t[1]<15) {print; bad=1}} END {exit bad}'
done
test "$(git rev-list --all --count)" -eq 1
test "$(git for-each-ref --format='%(refname)')" = refs/heads/main
test "$(git show -s --format=%s HEAD)" = 'Import release candidate'
git show -s --format=%B HEAD  # Review full message (including hook output).
test -z "$(git status --porcelain --untracked-files=all)"
git diff --stat "$old_tree" "$new_head"
git diff --exit-code "$old_tree" "$new_head"
```

The old tree ID exists locally because the identical import recreates it; the old commit ID does not. If an import-only delta is approved, compare using a separate disposable clone of the archive and fetch the local import `main` **into the comparison clone only**, then use `git diff --stat <old-head> <new-head>` and review the full diff. Never fetch old refs into the publication checkout. Do not put old hashes, discussion references, or histories into the new commit messages.

## 3. Cut over on GitHub (operator approval required)

1. Verify backups, signing credential availability, old tag inventory, and the clean local import before changing GitHub. Pause old release automation and disable pushes to the archive. In the old repo's settings, rename `rust_vst` to `rust_vst-archive`, make it private, and confirm its tags and releases are unchanged. Keep the archive URL only in private operator records. Creating a repo at the original slug supersedes GitHub's rename redirect; verify old clone remotes before anyone pushes again.
2. Create an **empty private** `davidhaggerty/rust_vst` on GitHub (no README, license, template, or fork relationship). Set up Actions and configure the repository secret entries through the operator's normal GitHub settings procedure. Names: `MACOS_SIGN_IDENTITY`, `MACOS_CERTIFICATE_P12`, `MACOS_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`. Do not echo values or put them in shell arguments, URLs, Git objects, or logs.
3. From the fresh import only, run `git remote add origin https://github.com/davidhaggerty/rust_vst.git` and verify in GitHub that it is the empty replacement. Push `git push -u origin main` (no `--mirror`, `--all`, or `--tags`). Audit the pushed repository from a clean clone after fetching all its branch and tag refs. Compare the remote `main` ID to the local import, confirm the expected single reachable commit, and run both PT checks again. On GitHub, verify `main` is the default branch and CI passed on that exact SHA on the **first push**. Configure branch rules and turn off the optional GitHub discussion and tracking features. Do not publish until CI is green and the tree/date/message checks pass. If CI fails, investigate while private and reverify any correction; a failed first push is not a passed cutover rehearsal.
4. Change the new repository to public only after those checks. Cut new release tags later from a verified `main` commit, after the release and host-validation gates appropriate to that build. Old tags and releases remain in the private archive; never recreate them as a migration shortcut. A future release refresh uses the dispatch on its existing tag, not a moved tag.

**Stop/rollback:** Before publication, keep the replacement private and untagged if any gate fails. Leave the archive intact and recover from the verified local candidate. If restoring the original slug is required, first vacate that slug by renaming the replacement, then rename the original back while retaining its private visibility. After publication, assume anyone could have copied the new repository; do not rely on a rename or visibility change to undo exposure.
