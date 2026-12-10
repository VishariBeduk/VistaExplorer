//! Linux equivalents of the StartVista commands (Fork / Edit / context menu).

use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn spawn(cmd: &mut Command) -> std::io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// "F" / Fork: open with the associated application.
pub fn open_default(path: &Path) -> Result<()> {
    spawn(Command::new("xdg-open").arg(path)).map_err(|e| anyhow!("xdg-open failed: {e}"))
}

/// Open a folder in the desktop file manager.
pub fn open_file_manager(dir: &Path) -> Result<()> {
    open_default(dir)
}

/// "E" / Edit: open in the default text editor (the text/plain handler),
/// regardless of the file's own type.
pub fn open_in_editor(path: &Path) -> Result<()> {
    if let Some(desktop) = default_text_editor() {
        if spawn(Command::new("gio").arg("launch").arg(&desktop).arg(path)).is_ok() {
            return Ok(());
        }
    }
    for editor in ["gnome-text-editor", "kwrite", "kate", "gedit", "mousepad", "xed"] {
        if spawn(Command::new(editor).arg(path)).is_ok() {
            return Ok(());
        }
    }
    Err(anyhow!("No graphical text editor found"))
}

fn default_text_editor() -> Option<PathBuf> {
    let out = Command::new("xdg-mime")
        .args(["query", "default", "text/plain"])
        .output()
        .ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if id.is_empty() {
        return None;
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share"));
        dirs.push(home.join(".local/share/flatpak/exports/share"));
    }
    dirs.push("/var/lib/flatpak/exports/share".into());
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(data_dirs.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    dirs.into_iter()
        .map(|d| d.join("applications").join(&id))
        .find(|p| p.is_file())
}

/// Context menu "Open terminal": try the usual Fedora/desktop terminals.
pub fn open_terminal(dir: &Path) -> Result<()> {
    let wd = format!("--working-directory={}", dir.display());
    let candidates: Vec<(&str, Vec<String>)> = vec![
        ("ptyxis", vec!["--new-window".into(), wd.clone()]),
        ("gnome-terminal", vec![wd.clone()]),
        ("konsole", vec!["--workdir".into(), dir.display().to_string()]),
        ("xfce4-terminal", vec![wd]),
        ("alacritty", vec![]),
        ("kitty", vec![]),
        ("foot", vec![]),
        ("xterm", vec![]),
    ];
    for (prog, args) in candidates {
        if spawn(Command::new(prog).args(&args).current_dir(dir)).is_ok() {
            return Ok(());
        }
    }
    Err(anyhow!("No terminal emulator found"))
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(anyhow!("Invalid folder name"));
    }
    let path = parent.join(name);
    std::fs::create_dir(&path).map_err(|e| anyhow!("Cannot create {}: {e}", path.display()))?;
    Ok(path)
}
