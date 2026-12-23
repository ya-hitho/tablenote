## tablenote

tablenote is a minimal, native spreadsheet app for Linux, ported from [Tables](https://github.com/taylorotwell/tables) for macOS. It is like Apple Notes for Excel.

- Over 100 of the functions you already know, from `SUM` and `IF` to `XLOOKUP`.
- Currency, percent and date formats, text styles, and cell colors.
- Sorting, filling, and undo.
- CSV import and export.
- Tables kept on this computer, or in Dropbox, Nextcloud, ownCloud, Google Drive, pCloudDrive, Proton Drive or any folder you choose.
- A built-in MCP server, so you can modify tables from Claude Code, Codex or another MCP client.

tablenote is written in Rust with [Rune](https://github.com/anomalyco/rune).

<p align="center">
<picture>
<source media="(prefers-color-scheme: dark)" srcset="assets/screenshot-dark.png">
<img src="assets/screenshot-light.png" width="750" alt="tablenote showing a monthly budget">
</picture>
</p>

## Installing tablenote on Arch Linux

tablenote uses Wayland or X11 through Rune. Install the runtime libraries, a Vulkan driver and a desktop portal for file dialogs:

```bash
sudo pacman -S --needed libxkbcommon wayland vulkan-icd-loader vulkan-radeon \
  xdg-desktop-portal xdg-desktop-portal-hyprland
scripts/install-linux.sh
```

Replace `vulkan-radeon` with `vulkan-intel` or `vulkan-nouveau` for your GPU. Replace `xdg-desktop-portal-hyprland` with `xdg-desktop-portal-gtk` on other desktops.

`scripts/install-linux.sh` runs `cargo build --release --locked` with the system Rust toolchain. It installs the binary to `~/.local/bin/tablenote`, the icon to `~/.local/share/icons/hicolor/256x256/apps/tablenote.png`, and the launcher to `~/.local/share/applications/tablenote.desktop`. To package the release under `dist/linux` without installing it, run `scripts/linux-app.sh`. Run the tests with `cargo test`.

Settings and the tables live under `~/.config/app.tablenote/`. You can also run tablenote headlessly from a debug build:

```bash
cargo run -- --snap tablenote.png
```

## Connecting Your Agents

tablenote speaks [MCP](https://modelcontextprotocol.io), so an agent can read, create and edit your tables while you watch. Ctrl-Z takes back an agent's edits one step at a time, and agents can't delete a table.

Click "Connect Claude" or "Connect ChatGPT" in the sidebar to add tablenote to the settings of an installed Claude Code, Claude Desktop or Codex app. Or add it by hand.

To add tablenote to Claude Code:

```bash
claude mcp add --scope user tablenote -- ~/.local/bin/tablenote mcp
```

To add tablenote to Codex:

```bash
codex mcp add tablenote -- ~/.local/bin/tablenote mcp
```

Then ask for something like "Make a table comparing these three quotes". tablenote opens by itself if it is closed.
