# Code signing policy

**Status:** Windows releases are not signed yet. Cajonera is applying to the
SignPath Foundation program for open source projects. This page describes how
signing works from the first signed release, and the release notes will say
which one that is.

Free code signing provided by [SignPath.io](https://signpath.io), certificate
by [SignPath Foundation](https://signpath.org).

## What is signed

- `cajonera.exe`, in the installer, the portable ZIP and the update channel.
- The Windows installer, `Cajonera-<version>-x64-setup.exe`.

Only files built from this repository by its
[release workflow](../.github/workflows/release.yml) on GitHub-hosted runners
are submitted for signing. Windows shows SignPath Foundation as the publisher
of signed files. Linux and macOS packages are outside this policy.

Every release also includes `SHA256SUMS`. The built-in updater separately
checks an Ed25519 signature before it installs a version.

## Team roles

- **Committers and reviewers:** [Javier Cordero](https://github.com/javicordero).
  Changes from other contributors arrive as pull requests and are reviewed
  before they are merged.
- **Approvers:** [Javier Cordero](https://github.com/javicordero). Each release
  is approved by hand before it is signed.

## Privacy policy

Cajonera has no accounts, telemetry or crash reporting, and its author runs no
server that receives data from it. It connects to other systems only for this:

- **Updates.** Copies installed with the Windows installer, or per user from
  the Linux tarball, ask GitHub for a new version shortly after starting and
  every six hours, and download it when there is one. Turn off **Settings →
  Updates → Download updates automatically** to stop these checks. The portable
  ZIP does not check for updates.
- **Web bookmarks.** Opening the bookmarks view requests the pages saved there,
  and the images they link to, to show a preview. A new library starts with one
  bookmark, to a GitHub page, which you can delete.
- **What you open.** Network folders, servers, paired phones and web links are
  contacted when you use them, and SMB servers are searched for when you ask.

These requests carry no file names, folder names or identifiers created by
Cajonera. As with any connection, the other side sees your IP address. GitHub
handles its part under the
[GitHub Privacy Statement](https://docs.github.com/site-policy/privacy-policies/github-privacy-statement).

## Changes to your system

The Windows installer works per user, without administrator rights. The desktop
shortcut and setting Cajonera as the default file manager are optional and
start unchecked. Uninstall it from **Settings → Apps → Installed apps**, which
also restores the previous default file manager.

## Report a problem

If a signed file looks wrong or behaves unexpectedly, open an
[issue](https://github.com/javicordero/cajonera/issues).
