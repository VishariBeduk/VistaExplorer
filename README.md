# VistaExplorer

A Linux (Fedora) port of the **FileExplorerView** from StartVista (WPF/Prism), written in Rust + Slint.

## Build & run
```
sudo dnf install gtk3-devel     # native folder dialog (rfd)
cargo run --release             # asks for a folder at start
cargo run --release -- ~/some/folder   # skip the dialog
cargo run --release -- --slideshow [DIR]   # only the slide show (no DIR: resume the last session)
cargo test
```

## Usage
| Key | Action |
|-----|--------|
| ↑ ↓ PgUp PgDn Home End | move the selection in the active pane |
| ← → / Enter (folders) | collapse or go to parent / expand or go to first child / toggle |
| Tab | switch between the Folders and Files panes |
| E (files) | open in the default text editor |
| F / Enter / double-click (files) | open with the default application (xdg-open) |
| S (files) | show the previewed image full-window (double-clicking the preview does too) |
| F5 | refresh the tree |
| S (folders) | slide show of the selected folder (also in the right-click menu) |
| F11 | toggle full screen |
| Esc | close the picture overlay or the new-folder dialog (the main window stays open) |

Right-click a folder for: Copy path, Open in file manager, Open terminal here, New folder…, Slide show

## Slide show
Shows all images below the folder (jpg, jpeg, png, bmp, gif, tif; RAW files cr2/cr3/nef/arw/rw2 are listed
but cannot be decoded yet) and advances every 6 s. Press `?` in the window for the shortcuts:

| Key / mouse | Action |
|-----|--------|
| ← / → | direction (steps once when paused) |
| Space / N | pause / next slide |
| F5 | start |
| + / − | faster / slower (6 s … 1 s, 750 … 1 ms) |
| Home / End, 2 / 3 / 4 | first / last, skip 10 / 100 / 1000 |
| D or Del / S | move the image into the `d` / `s` subfolder of the slide show folder |
| H / L / R | flip / rotate left / rotate right |
| P | pause and show the pixel size |
| click / right-click | fill the window / 1:1 pixels (again: reset); wheel zooms, drag pans; 1 resets |
| M / Z | size the window to the screen height (position only applies on X11) |
| I, F11, Esc | toggle status, full screen, close |

The folder and slide are saved to `~/.config/vista-explorer/slideshow.conf` on close.

Preview modes: Content preview, Binary mode (hex dump, first 64 KiB), Full text, Extracted text, Properties.

Text in the preview pane can be selected with the mouse (or Shift+arrows) and copied with Ctrl+C or the
right-click menu; Ctrl+A selects all. The **Copy** button in the preview header copies the whole text.
Plain keys still navigate the folder/file lists while the text has focus.

## Not ported (yet)
* Format-specific binary parsers (JPEG/EXIF, PNG, TIFF, CR2, NEF, MP3, PE, LNK, MSG). Binary mode shows the plain hex dump instead.
* Music player, file-processing windows and the text-edit window.
* Slide show keys X (move a numbered series) and G (PNG-only list).
