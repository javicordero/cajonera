# Cajonera 0.6.5

## Highlights

- **Integrated titlebar & full-width chrome**: the tab strip now merges into the native window titlebar (`window_drag`, `chrome_insets`, `caption_color`). In single-pane mode, the navigation toolbar and command bar span the full width of the window above the sidebar, with slightly larger bar/button heights and a wider search input (`420pt`). The trailing overflow menu button hides when the toolbar fits.
- **Trash as an integrated folder view**: replaced the modal dialog with a folder-style details table (`Name`, `Original Location`, `Deleted`, `Size`, `Type`) backed by `trash::os_limited::metadata`, row selection, sorting via the `Sort` dropdown, right-click context menu (`Restore`, `Delete`, `Empty Trash`, `Reload`), single-item permanent delete with inline confirmation, and `Reload` / `Empty Trash` integrated into the command bar (with unsupported file actions shown disabled).
- **Bookmarks & unified view controls**: removed the redundant bookmarks header bar and integrated `New Collection`, `Add Bookmark`, and the Grid/List toggle into the command bar. Removed the active background box from view switchers (accent icon only), unified the primary button style with solid accent fill, added inline `+ <name>` collection creation in the Add Bookmark dialog, and added a filled `BOOKMARK_SOLID` icon for active sidebar bookmarks.
- **Sidebar & context menu polish**: removed the double vertical line between the sidebar and main pane, enlarged sidebar section headers slightly, aligned the saved layout name input vertically, stopped context menus from auto-highlighting the first row on right-click, routed Favorites `Customize section...` to `SidebarProperties`, and grouped Bookmarks header context menu actions with `Add Bookmark` and `New Collection`.

## Packaging & verification

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --locked -p cajonera -p cajonera-core` (394 + 605 passing)
- Release PR merged into `main`: #38
