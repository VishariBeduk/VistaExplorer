# VistaExplorer

A Linux (Fedora) port of the **FileExplorerView** from StartVista (WPF/Prism), written in Rust + Slint.

## Build & run
```
sudo dnf install gtk3-devel     # native folder dialog (rfd)
cargo run --release             # asks for a folder at start
cargo run --release -- ~/some/folder   # skip the dialog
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
| F11 | toggle full screen |
| Esc | close the overlay, or quit |

Right-click a folder for: Copy path, Open in file manager, Open terminal here, New folder…

Preview modes: Content preview, Binary mode (hex dump, first 64 KiB), Full text, Extracted text, Properties.

## Not ported (yet)
* Format-specific binary parsers (JPEG/EXIF, PNG, TIFF, CR2, NEF, MP3, PE, LNK, MSG). Binary mode shows the plain hex dump instead.
* Slideshow, music player, file-processing windows and the text-edit window.
