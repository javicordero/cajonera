# Cajonera 0.13.0

Buttons now have clear roles and dialogs a single main action. Quick Open learns
from use, paths can be copied in several formats, and Windows can open Cajonera
with `Win+E`. Quick Look also starts audio and video on its own.

## Interface

- **Button hierarchy:** primary, normal, quiet, row and destructive tones, with
  at most one violet button per screen and always last. Cancel and Close stay
  unboxed except next to a destructive button or when they are the only action;
  solid red only confirms an irreversible action.
- **Copy conflicts:** each option is a card that explains what it does, with
  shorter explanations in short windows.
- **Icons view:** tiles no longer show under the pinned Folders and Files
  headers.
- **Sidebar devices:** capacity bars line up, and the eject button no longer
  moves them.
- **Task Center:** Cancel is a full-width secondary button.

## Navigation, search and clipboard

- **Quick Open ranking:** matches rank by frequency with a 14-day half-life,
  exact names and paths stay first, and an empty query suggests up to 12 items
  from local history. History can be cleared or disabled in Settings.
- **Copy Path As…:** copy the selection, or the open folder when nothing is
  selected, as name only, without extension, quoted for the terminal, relative,
  URI, UNC or WSL path.
- **Double-click empty space:** optionally opens a terminal in that folder (off
  by default).
- **Click area:** optionally make only the icon and name of List and Details
  rows take clicks, so the rest of the row acts as empty space.
- **Windows:** Settings → General → System integration can open Cajonera with
  `Win+E`, with an optional installer task. Turning it off restores what was
  there.

## Quick Look and Linux

- Audio and video start playing as soon as Quick Look shows them; mute is kept
  until Quick Look closes.
- On Linux, missing GStreamer plugins are named with what to install instead of
  reporting an unsupported format.
- The `.deb` and `.rpm` recommend the GStreamer plugins.

Cajonera is a pre-alpha. The macOS packages remain experimental.

[Download Cajonera 0.13.0 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.13.0)
