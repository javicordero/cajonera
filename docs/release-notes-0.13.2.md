# Cajonera 0.13.2

This maintenance release updates how Cajonera is built and published.
The application behaves the same as in 0.13.1. If you already use 0.13.1,
you can skip this update.

- Release pull requests now have merge priority so other changes are less
  likely to invalidate packages while they are being built.
- macOS builds can reuse compiled dependencies across version bumps.
  The build checks for missing caches twice a week.

Cajonera is a pre-alpha. The macOS packages remain experimental.

[Download Cajonera 0.13.2 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.13.2)
