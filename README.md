## tablenote

tablenote is a minimal, native spreadsheet app for Linux, ported from [Tables](https://github.com/taylorotwell/tables) for macOS. It is like Apple Notes for Excel.

- Currency symbols, number separators and date names follow the system locale (`LC_MONETARY`, `LC_NUMERIC` and `LC_TIME`), with `Rp` for Indonesian locales and as the fallback.
- Currency, accounting, percent and date formats, text styles, and cell colors. Accounting keeps the currency at the left edge and the amount right-aligned with negatives in parentheses. Choosing Date shows a date style selector on the toolbar: Short Date (`dd-mm-yy`), Medium Date, Long Date (`dddd, dd mmmm yyyy`), ISO Date (`yyyy-mm-dd`), Day/Month/Year (`dd/mm/yyyy`), and Month and Year (`mmmm yyyy`).
- System, light and dark themes, plus **Dark with Light Cells** (dark window chrome around a light sheet), chosen from the toolbar or the View menu and remembered across launches.
- The window title follows the name of the open table.
- Over 100 of the functions you already know, from `SUM` and `IF` to `XLOOKUP`.
- Wrap text inside cells, with rows growing to fit their wrapped lines. Resizing a column refits wrapped rows. `Shift+Enter` adds a line break inside the cell. At the start of a line, `- ` turns into a bullet, and `1. ` starts a numbered list. Pressing `Shift+Enter` on a bullet or numbered line adds the next bullet or number (`2. `, `3. ` and so on). Return commits the cell.
- A toolbar button toggles thicker high-contrast table grid lines: pure black on light themes and pure white on dark themes. The setting stays with the table when saved, moved, copied, or synced. **Bold Gridlines** and **Unbold Gridlines** in a cell's context menu apply the same bold lines to every edge of the selected cells, including edges shared inside the selection, and save with the cell formatting.
- Merge cells into one area and split them again. The merged area keeps the top-left cell's value and style.
- Freeze panes. Keep rows at the top and columns at the left in view while the rest scrolls. Freeze at the selected cell, through a row or column header, or with Freeze Top Row and Freeze First Column. Frozen rows stay out of sorting and repeat on every PDF page in tall exports.
- Column widths and row heights resize by dragging their header edge, including every selected column or row at once. Double-click a column edge to fit its contents or a row edge to reset its height.
- View zoom from 50% to 400% in 5% steps with `Ctrl+=`, `Ctrl+-` and `Ctrl+0`. Zoom scales cells only; the column and row headers keep their size.
- Sorting, filling, and undo.
- Copy Values from the cell context menu or `Ctrl+Shift+C` copies selected cells as raw, unformatted values and formula results in tab-separated text. Regular Copy keeps formatted display text and tablenote cell formatting for pasting.
- CSV import and export, workbook import for `.xlsx`, `.xlsm`, `.xlsb`, `.xls` and `.ods` files with one table per worksheet, and **Export Directory as XLSX…** to save every table in the selected directory as worksheets in one Excel workbook.
- PDF export from the File menu or the More menu. The page size follows the table's content. Each page uses white paper with cell styles, wrapped and merged cells, and light gridlines. Tall tables split between rows and repeat the frozen rows on every page. Wide tables scale down to fit the 20 inch page width limit. The save dialog lets you choose the file name and location.
- Multiple directories at once: keep tables in the local default, any number of local folders or mounted cloud drives such as Dropbox, Nextcloud, ownCloud, Google Drive, pCloudDrive or Proton Drive, and any rclone remote configured on Linux (Google Drive, OneDrive, Dropbox, SFTP, S3 and others). Selecting a directory from the storage menu shows only that directory's tables and sets where new tables go. Each table belongs to one directory. In the directory list, hovering an added local directory or remote shows a small remove icon; removing it forgets the directory and its tables in tablenote without deleting the directory or its files. Hovering **Add Remote Directory** opens the configured rclone remotes in a list to the right.
- Move or copy any table to another directory from its list context menu or the More menu. Moving the open table follows it to the new directory; copying creates a separate table there. Tables in other directories stay hidden until that directory is selected.
- Pin tables to keep them at the top of their directory in a Pinned section. Pin or unpin from a table's context menu or the More menu; the pin state stays with the table and syncs with its file.
- A built-in MCP server, so you can modify tables from Claude Code, Codex or another MCP client.

tablenote is written in Rust with [Rune](https://github.com/anomalyco/rune).

## Importing spreadsheets

Use **File → Import Spreadsheet…** or `Ctrl+O` to pick an `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods`, `.csv`, `.tsv` or `.txt` file. Import errors appear in a dialog with the file path and reason.

For a workbook, every worksheet, including hidden worksheets, becomes its own new table named after the worksheet tab. The tables are saved in the currently selected directory, the first worksheet opens, the first row stays in view as the table header, and the original workbook is left unchanged.

Supported formulas import as live formulas and recalculate in tablenote. Unsupported formulas, including cross-sheet references, import the cached result saved in the workbook when present, otherwise the formula stays as plain text, and a warning reports how many cells were replaced or kept as text. In `.ods` files, same-sheet OpenFormula references such as `[.B2:.B3]` are converted to `B2:B3`; cross-sheet references are kept as text or cached values. Values, dates and booleans import from every format. Basic cell formatting such as bold, italic, alignment and percent formats imports from `.xlsx` and `.xlsm` only; `.xlsb`, `.xls` and `.ods` import values, dates, booleans and formulas without cell styling. Merged cells, column widths, row heights, charts, and conditional formatting are not imported. Workbooks with populated cells beyond 100,000 rows or 702 columns are rejected.

## Exporting a directory to Excel

Use **File → Export Directory as XLSX…** or **Export Directory as XLSX…** in the More menu to save every table in the selected directory as one `.xlsx` workbook. Each table becomes a worksheet named after its title, in sidebar order with pinned tables first. Duplicate or invalid worksheet names are adjusted, and tables already in Recently Deleted are left out.

Values, formulas, currency, accounting, percent and date formats, text styles, colors, wrapped text, merged cells, frozen rows and columns, column widths and row heights carry into the workbook. PDF export carries the same styling, including the thicker gridlines for bold tables and cells styled with Bold Gridlines. SPARK formulas export their drawn result as text because Excel has no SPARK function. The `export_directory_xlsx` MCP tool exports the selected directory the same way through the save dialog and returns the saved path or `Export cancelled`.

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
  xdg-desktop-portal xdg-desktop-portal-hyprland rclone
scripts/install-linux.sh
```

Replace `vulkan-radeon` with `vulkan-intel` or `vulkan-nouveau` for your GPU. Replace `xdg-desktop-portal-hyprland` with `xdg-desktop-portal-gtk` on other desktops.

`scripts/install-linux.sh` runs `cargo build --release --locked` with the system Rust toolchain. It installs the binary to `~/.local/bin/tablenote`, the icon to `~/.local/share/icons/hicolor/256x256/apps/tablenote.png`, and the launcher to `~/.local/share/applications/tablenote.desktop`. To package the release under `dist/linux` without installing it, run `scripts/linux-app.sh`. Run the tests with `cargo test`.

### Local CI on push

Enable the native pre-push gate once per clone:

```bash
git config core.hooksPath .githooks
```

Every `git push` then runs `local-ci check` from `.githooks/pre-push` at low priority (`nice -n 10`): clippy, shellcheck, the test suite, and `scripts/linux-app.sh` to build the release under `dist/linux`. A failed stage stops the push. Reports land in `.git/local-ci/`. Run the same gate by hand with `local-ci check`.

### Releases

Every push to `main` builds `dist/tablenote-linux-x86_64.tar.gz` in GitHub Actions and publishes it as a GitHub Release after the tests for that commit pass. The first release is `v0.2.0`; each later push increments the patch, `v0.2.1`, `v0.2.2`, and so on. A manual run or rerun for the same commit republishes its existing version instead of making another. `.lazygit.post-push.sh` mirrors `main` to GitHub when a push lands on Gitea.

Builds keep resource use low: Cargo runs at most four jobs, dev builds carry no debug info, and clang with lld links the large binaries. Rune's dependencies are optimized once in release; this crate itself uses optimization level 0 in release so a one-file rebuild takes about 7 seconds here instead of over 30.

Settings and the tables live under `~/.config/tablenote/`. You can also run tablenote headlessly from a debug build:

```bash
cargo run -- --snap tablenote.png
```

### Remote directories with rclone

tablenote on Linux connects remote directories through [rclone](https://rclone.org). Configure a remote once with `rclone config`, then open the storage menu at the bottom of the sidebar and choose **Add Remote Directory**. Pick the remote from the submenu. Local directories use **Add Local Directory…**, and the storage menu lists local and remote directories in separate sections.

tablenote keeps the remote's tables in `Tables` on the remote root, creating it on first use. If the remote root already holds `.table` files, tablenote uses the root instead. The remote's tables sync in the background like any local directory, and table moves, copies and pins work across remotes. `rclone listremotes` shows the remotes that appear in the menu.

## Connecting Your Agents

tablenote speaks [MCP](https://modelcontextprotocol.io), so an agent can read, create and edit your tables while you watch. Ctrl-Z takes back an agent's edits one step at a time, and agents can't delete a table.

Click **Connect OpenCode** in the sidebar to add tablenote to OpenCode's global config (`~/.config/opencode/opencode.json`, or `$XDG_CONFIG_HOME/opencode/opencode.json`). OpenCode reloads the server without a restart.

Or add it by hand:

```bash
opencode mcp add --global tablenote -- ~/.local/bin/tablenote mcp
```

Or put this under `mcp.servers` in `opencode.json`:

```json
"tablenote": {
  "type": "local",
  "command": ["/home/you/.local/bin/tablenote", "mcp"]
}
```

Then ask for something like "Make a table comparing these three quotes". tablenote opens by itself if it is closed. The MCP `get_selection` tool returns the active cell, selected range and active cell's value in the table on screen. The MCP `export_pdf` tool exports a table as a PDF and always opens the save dialog so you choose where to save it. The MCP `export_directory_xlsx` tool exports every table in the selected directory as worksheets in one XLSX workbook. The MCP `import_xlsx` tool accepts an absolute local path to an `.xlsx`, `.xlsm`, `.xlsb`, `.xls` or `.ods` file, adds a new table for each worksheet in the selected directory, and returns the new table IDs and any formula warning.

## Credits

- [Taylor Otwell](https://github.com/taylorotwell) made [Tables](https://github.com/taylorotwell/tables), the original macOS app and design that tablenote ports to Linux.
- [LenonCalsavara](https://github.com/LenonCalsavara) made [tables-linux](https://github.com/LenonCalsavara/tables-linux), whose XLSX importer in `src/excel.rs` is adapted here for workbook import.
- [Anomaly](https://github.com/anomalyco) made [Rune](https://github.com/anomalyco/rune), the native UI framework tablenote is built with.
- [Tailwind CSS](https://tailwindcss.com) provides the default colour palette used for cell colours.
- [calamine](https://github.com/tafia/calamine) reads spreadsheet workbooks in Rust, and [rust_xlsxwriter](https://github.com/jmcnamara/rust_xlsxwriter) writes Excel workbooks.
- tablenote also uses [Rust](https://www.rust-lang.org), [serde](https://serde.rs) and [rclone](https://rclone.org).

## AI development disclaimer

This repository is worked on with the [OpenCode](https://opencode.ai) harness using the DeepSeek V4.1 Flash 1214 model.

## License

tablenote is open source under the [MIT License](LICENSE). Third-party projects keep their own licenses.
