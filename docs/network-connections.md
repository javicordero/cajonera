# Network & cloud connections (SMB, WebDAV, SFTP & rclone)

Status: implemented for Windows, Linux and macOS (SMB, WebDAV, SFTP and Cloud via `rclone`). A custom virtual
filesystem remains out of scope, so SFTP relies on GVfs or SSHFS-Win and online cloud remotes rely on `rclone mount`. On Windows, SFTP
has not been checked yet against a real server with SSHFS-Win installed.

## Capabilities

1. **Address validation (`cajonera_core::network::{SmbShare, WebDavShare, SftpTarget, RcloneTarget, NetworkTarget}`)**:
   - **SMB**: accepts explicit UNC (`\\server\share`) and `smb://server/share`
     addresses (including URL-encoded share names and trailing separators).
   - **WebDAV**: accepts explicit `https://`, `http://`, `davs://`, and `dav://`
     URLs with optional custom ports and subpaths.
   - **SFTP**: accepts `sftp://[user@]server[:port][/folder]`, and `user@server` when the
     SFTP option is selected. Folders start at the server's root. The user is part of the
     connection's identity; a name in the address wins over the one in the form.
   - **Cloud (`rclone`)**: accepts `rclone://remote[/folder]`, `remote:[folder]`, or a
     bare `remote` name when the Cloud (`rclone`) option is selected. Lists configured
     remotes via `rclone listremotes --long` and mounts them on demand with `rclone mount`
     (FUSE on Linux, WinFsp on Windows, macFUSE/FUSE on macOS).
   - Rejects embedded passwords, wildcards, query strings, fragments, empty
     hosts, and `.` / `..` traversal segments without touching the network.
2. **Manual SMB, WebDAV & SFTP connection & disconnect (`NetworkBackend`)**:
   - **Windows (`cajonera-winshare::network`)**: uses `WNetAddConnection2W`
     (without assigning a drive letter) and `WNetCancelConnection2W` for both
     SMB UNC shares and WebDAV endpoints via the Windows WebClient
     Mini-Redirector (`\\host@SSL[@port]\DavWWWRoot\...`). Respects
     pre-existing OS session connections (`owned = false`) and only disconnects
     connections created by Cajonera.
   - **Linux (`cajonera_core::network`)**: delegates to `gio mount` / `gio info`
     (GVfs) with credentials piped over `stdin` (never CLI arguments or environment
     variables). Requires `gvfs-fuse` (`gvfsd-fuse`) to expose a local
     filesystem path; if GVfs mounts without a local path, Cajonera reports
     `NetworkError::NoLocalPath` with actionable guidance instead of crashing
     or introducing a virtual filesystem.
   - **SFTP on Linux**: mounts the server with `gio mount` and answers its prompts one by
     one. When the server is not in `known_hosts`, Cajonera stops and shows the fingerprint
     that `ssh` reads from it. Accepting it adds that exact key to `known_hosts`, and SSH
     refuses any other. GVfs' own question is never accepted, because it may come without a
     fingerprint. A changed key always stops the connection. Without a password, SSH keys and the agent are used; the
     password field also serves as the key's passphrase.
   - **SFTP on Windows**: mounts `\\sshfs.r\user@server!port\folder` (password) or
     `\\sshfs.kr\...` (key in `.ssh\id_rsa`) through WinFsp and SSHFS-Win, without a drive
     letter. Only WinFsp's network provider is asked, so the password never reaches an SMB
     server with that name.
3. **Authentication & secure credential storage**:
   - Supports anonymous/guest and session-only authentication.
   - Optional credential persistence requires explicit user opt-in and uses
     Windows Credential Manager (`CredWriteW`/`CredReadW`/`CredDeleteW`) or
     Linux Secret Service (`secret-tool`). Never falls back to plaintext files;
     `Credentials::fmt` redacts passwords.
4. **User-initiated SMB discovery (`DiscoveryProvider`)**:
   - Triggered explicitly by the user, cancellable, and never runs
     automatically or performs IP sweeps.
   - **Windows**: bounded `WNetOpenEnumW(RESOURCE_GLOBALNET)` container
     enumeration.
   - **Linux**: `avahi-browse -t -r -p _smb._tcp` (DNS-SD).
   - Manual address entry always remains available.
5. **Saved connections (`SavedConnectionsStore`)**:
   - Stored atomically in `network_connections.toml` (schema v1, `.bak` on
     corruption) with metadata only (`id`, `label`, `server`, `share`, optional
     `username`, `remember_credentials`). Never stores passwords and never
     auto-reconnects at startup.
6. **UI integration**:
   - "Connect to server…" (`Conectar a servidor…`) is always accessible from the
     sidebar even when the Network section is empty.
   - Runs connect and discovery on background worker threads polled by the UI,
     keeping the interface responsive and avoiding speculative probes on
     unreachable servers.

## Known limits

- SSHFS-Win turns off the check of the server's identity, and Cajonera cannot turn it
  back on. The dialog says so: use SFTP on Windows only on networks you trust.
- GVfs does not check the identity of servers on loopback addresses.
- SFTP is not available on macOS, which has no built-in way to mount it.
- Servers that ask for a verification code after the password are not supported.
- IPv6 literals are not yet supported. SMB addresses also reject ports and
  subdirectories.
- On Linux, the GVfs module for each protocol is a separate package on some
  distributions. SMB needs `gvfs-smb` on Arch; WebDAV needs `gvfs-dnssd` on Arch.
  Debian and Ubuntu ship both in `gvfs-backends`. SFTP is part of `gvfs` on Arch and of
  `gvfs-backends` on Debian and Ubuntu, and needs the OpenSSH client.
- GVfs may mount a parent of the WebDAV folder you enter, so the local path can be
  a folder below the mount directory.
- On Windows, WebDAV mounting requires the system **WebClient** service to be
  running; plain HTTP (`http://`) Basic authentication is blocked by Windows
  unless explicitly enabled in the OS WebClient configuration (HTTPS is
  recommended).
- On Linux, browsing an SMB or WebDAV share mounted via GVfs requires
  `gvfs-fuse` (`gvfsd-fuse`) so that `gio info` exposes a local path under
  `$XDG_RUNTIME_DIR/gvfs/`.
- Real isolated SMB tests on Windows use a temporary local share or loopback
  fixture; on WSL Arch without `smbd` installed, Linux SMB mount verification is
  limited to unit/simulated tests and `gio`/`avahi-browse` checks.
