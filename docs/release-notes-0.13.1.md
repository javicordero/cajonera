# Cajonera 0.13.1

A small maintenance release with one interface fix, the MIT license declared in
every local crate, and the new code signing and privacy policy.

## Fixes

- **Rename in Icons view:** the rename field grows over the tiles below to show
  long names, up to eight lines, then scrolls; the listing scrolls when the
  field would not fit in view.

## Documentation and licensing

- **Code signing and privacy policy:** the new
  [policy](https://github.com/javicordero/cajonera/blob/main/docs/code-signing-policy.md)
  describes what will be signed once Cajonera is accepted into the SignPath
  Foundation program and what network connections the app makes. The Windows
  installer remains unsigned for now, so SmartScreen may warn.
- The MIT license is now declared in every local crate manifest, including the
  vendored updater.
- The READMEs and installer documentation link to the code signing policy.

Cajonera is a pre-alpha. The macOS packages remain experimental.

[Download Cajonera 0.13.1 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.13.1)
