# Publishing & Release Checklist

This guide covers everything to verify locally before tagging and pushing a release (for example `v0.1.x`). Pushing a `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml), which runs the verification suite and builds signed installers for Linux, macOS (`aarch64` + `x86_64`), and Windows.

---

## 1. Bump Version Files

Make sure the new version (`X.Y.Z`, without the leading `v`) matches across all manifests and lockfiles:

- `package.json` → `"version": "X.Y.Z"`
- `package-lock.json` → update via `npm install --package-lock-only`
- `src-tauri/Cargo.toml` → `version = "X.Y.Z"`
- `src-tauri/Cargo.lock` → update via `cargo check --manifest-path src-tauri/Cargo.toml`
- `src-tauri/tauri.conf.json` → `"version": "X.Y.Z"`
- `RELEASES.md` → add release notes section for `## vX.Y.Z`

---

## 2. Run All CI Checks Locally

The `verify` job in `.github/workflows/release.yml` runs these exact checks before building installers. Run them all locally first:

```bash
npm test && \
npm run build && \
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check && \
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

If `cargo fmt` fails, auto-format and re-check:

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml
```

If `cargo test --locked` fails because `Cargo.lock` is out of date after a version bump, update the lockfile and re-run:

```bash
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

*(Optional)* If you changed JavaScript dependencies, verify a clean install works:

```bash
npm ci
```

---

## 3. Check Git State

Before tagging, confirm everything is committed and pushed:

```bash
git status
```

- Working tree is clean (no modified or untracked files left behind).
- You are on `main` (or your intended release branch) and latest commits are pushed:
  ```bash
  git push origin main
  ```
- The tag does not already exist locally or on `origin`.

---

## 4. Tag and Push

```bash
git tag v0.1.x
git push origin v0.1.x
```

Once pushed, GitHub Actions will:
1. Run the `verify` job (`npm ci`, `npm test`, `npm run build`, `cargo fmt --check`, `cargo test --locked`).
2. Run the `bundle` matrix across `ubuntu-24.04`, `macos-latest` (`aarch64-apple-darwin` & `x86_64-apple-darwin`), and `windows-latest`.
3. Create and publish the GitHub Release (`ORBIT v0.1.x`) with signed installers (requires `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` repository secrets).

---

## 5. Recovering from a Failed Release Tag

> **Important:** Pushing a fix commit to `main` does **not** move an existing tag, and clicking **Re-run jobs** in GitHub Actions will still check out the old tagged commit. You must delete the old tag and re-tag the new commit.

You can check which commit a tag currently points to with:

```bash
git log --oneline -n 5 --decorate
```

If the tag is behind `main` (or points to a broken commit), delete it locally and remotely, push your fix, and re-tag:

```bash
# 1. Remove the failed tag
git tag -d v0.1.x
git push origin :refs/tags/v0.1.x

# 2. Fix the issue, re-run the checks in Step 2, commit, and push
git add -A
git commit -m "fix: ..."
git push origin main

# 3. Re-tag the latest commit and push
git tag v0.1.x
git push origin v0.1.x
```
