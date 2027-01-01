# Cajonera 0.14.0

Connect to SFTP servers on Linux and Windows, open and extract
password-protected archives, and move cut files between windows.

## Network

- **SFTP connections:** Connect to Server now offers SFTP with a password or an
  SSH key. On Linux, the first connection shows the server's key fingerprint
  for you to accept and remembers the accepted key; a changed key stops the
  connection. On Windows, SFTP uses WinFsp and SSHFS-Win. Windows cannot verify
  the server's identity, so use it only on networks you trust. SFTP is not
  available on macOS, and servers that ask for a verification code after the
  password are not supported.
- Requirements and limits are in
  [Network connections](https://github.com/javicordero/cajonera/blob/main/docs/network-connections.md).

## Archives

- **Password-protected archives:** A password-protected ZIP, 7z or RAR asks
  for its password when you browse it, extract it with Extract Here or Extract
  To, or open a file inside it. A wrong password asks again, and cancelling
  stops that listing, extraction or opening without writing anything to the
  destination.
- The password is kept in memory until Cajonera closes and is never written to
  disk. A file opened from inside the archive is decrypted to the cache folder
  like any other. Archives remain read-only.

## Fixes

- **Cut across windows:** Cut files in one window and paste them in another now
  moves them instead of copying them and leaving the originals behind.
- **Tab strip:** leaves a minimum of 64 px after the new-tab button so the
  window can always be dragged; tabs scroll earlier when they overflow.

Cajonera is a pre-alpha. The macOS packages remain experimental. SFTP works on
Linux and Windows only, and the Windows side still needs a check against a real
server with SSHFS-Win installed.

[Download Cajonera 0.14.0 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.14.0)
