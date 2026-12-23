# Releases

## Branches

- `dev`: day-to-day work. Pushing to `dev` runs nothing.
- `main`: released versions. It only changes through a pull request from `dev` that is merged by hand.

## Release flow

1. Bump `version` in `Cargo.toml` (the `[workspace.package]` section) on `dev`, and in `CHANGELOG.md` rename `## Unreleased` to `## <version> (<date>)`.
2. Open a pull request `dev` → `main` on GitHub, titled `chore(release): v<version>`.
3. The pull request runs CI (formatting, clippy, and tests on Windows, macOS, and Linux). Wait for it to pass, then merge by hand.
4. The merge into `main` runs the **Release** workflow. It builds every package below and creates a GitHub release tagged `v<version>`, whose notes are that version's part of `CHANGELOG.md` followed by GitHub's list of pull requests. It stops before building if the changelog doesn't have the version.

The workflow can also be started by hand from the Actions tab (**Release** → **Run workflow**).

## Packages

| System | Architecture | Installer | Portable |
|---|---|---|---|
| Windows | x64, arm64 | `-setup.exe` | `-portable.exe` (x64 only) |
| macOS | Universal (Apple Silicon and Intel) | `.dmg` | |
| Linux | x64, arm64 | `.deb` | `.AppImage` |

File names look like `hexa-v<version>-<system>-<architecture>.<ext>`, for example `hexa-v0.1.0-windows-x64-setup.exe`.

Notes:

- The macOS app is signed ad hoc, not with an Apple developer ID. On first launch, right-click `Hexa.app` and choose **Open**.
- The Linux arm64 build runs on GitHub's `ubuntu-22.04-arm` runners. Linux builds use Ubuntu 22.04 so they also run on older distributions.
- Packaging files live in `packaging/`: the icon, the Inno Setup script, the Linux `.desktop` file, and the macOS `Info.plist`.

If a release for that version tag already exists, the Release workflow does not create a new one. Bump the version first.

## Branch protection

So that releases only happen through a manual merge, set a rule for `main` in GitHub → Settings → Branches:

- Require a pull request before merging.
- Require status checks to pass: `ci`.
- Do not allow direct pushes.

## Workflows

- `.github/workflows/ci.yml`: formatting, clippy, and tests on Windows, Linux, and macOS for pull requests into `dev` and `main`. The `ci` job passes only when all three pass.
- `.github/workflows/pr-title.yml`: checks that pull request titles follow Conventional Commits (the release PR is titled like `chore(release): v0.4.0`).
- `.github/workflows/release.yml`: build and release when `main` changes.
