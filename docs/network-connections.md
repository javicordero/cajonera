# Network connections (SMB & WebDAV)

Status: implemented for Windows and Linux (SMB and WebDAV). SFTP and a custom
virtual filesystem remain out of scope.

## Capabilities

1. **Address validation (`cajonera_core::network::{SmbShare, WebDavShare, NetworkTarget}`)**:
   - **SMB**: accepts explicit UNC (`\\server\share`) and `smb://server/share`
     addresses (including URL-encoded share names and trailing separators).
   - **WebDAV**: accepts explicit `https://`, `http://`, `davs://`, and `dav://`
     URLs with optional custom ports and subpaths.
   - Rejects embedded credentials, wildcards, query strings, fragments, empty
     hosts, and `.` / `..` traversal segments without touching the network.
2. **Manual SMB & WebDAV connection & disconnect (`NetworkBackend`)**:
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

- IPv6 literals are not yet supported. SMB addresses also reject ports and
  subdirectories.
- On Linux, the GVfs module for each protocol is a separate package on some
  distributions. SMB needs `gvfs-smb` on Arch; WebDAV needs `gvfs-dnssd` on Arch.
  Debian and Ubuntu ship both in `gvfs-backends`.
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
