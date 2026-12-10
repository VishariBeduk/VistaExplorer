//! VistaExplorer: Linux port of the StartVista `FileExplorerView`.

slint::include_modules!();

mod actions;
mod files;
mod interval;
mod preview;
mod slideshow;
mod tree;

use files::{FileEntry, SortMode};
use preview::{Mode, Output};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tree::FolderTree;

/// Corresponds to the FileExplorerViewModel state.
struct State {
    tree: FolderTree,
    /// Visible tree row -> node index.
    rows: Vec<usize>,
    selected_node: usize,
    files: Vec<FileEntry>,
    selected_file: Option<usize>,
    sort: SortMode,
    mode: Mode,
    toast_timer: slint::Timer,
}

struct PreviewRequest {
    generation: u64,
    path: PathBuf,
    mode: Mode,
}

/// Background worker that builds previews; only the latest request is processed.
struct PreviewWorker {
    tx: mpsc::Sender<PreviewRequest>,
    generation: Arc<AtomicU64>,
}

impl PreviewWorker {
    fn new(app: slint::Weak<AppWindow>) -> Self {
        let (tx, rx) = mpsc::channel::<PreviewRequest>();
        let generation = Arc::new(AtomicU64::new(0));
        let gen = generation.clone();
        std::thread::spawn(move || {
            while let Ok(mut req) = rx.recv() {
                // Skip requests that are already superseded (e.g. holding the arrow key).
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                if gen.load(Ordering::SeqCst) != req.generation {
                    continue;
                }
                let out = preview::build(&req.path, req.mode);
                let gen = gen.clone();
                let my = req.generation;
                let _ = app.upgrade_in_event_loop(move |app| {
                    if gen.load(Ordering::SeqCst) == my {
                        apply_preview(&app, out);
                    }
                });
            }
        });
        PreviewWorker { tx, generation }
    }

    fn request(&self, app: &AppWindow, target: Option<(PathBuf, Mode)>) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        match target {
            Some((path, mode)) => {
                app.set_busy(true);
                let _ = self.tx.send(PreviewRequest { generation, path, mode });
            }
            None => {
                app.set_busy(false);
                app.set_preview_kind(0);
                app.set_preview_plain(SharedString::new());
            }
        }
    }
}

fn apply_preview(app: &AppWindow, out: Output) {
    app.set_busy(false);
    let plain: String = match out {
        Output::Text(text) => {
            app.set_preview_text(text.as_str().into());
            app.set_preview_kind(1);
            text
        }
        Output::Rich(lines) => {
            let plain = lines
                .iter()
                .map(|segs| segs.iter().map(|(t, _)| t.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            let v: Vec<RichLine> = lines
                .into_iter()
                .map(|segs| RichLine {
                    segs: ModelRc::new(VecModel::from(
                        segs.into_iter()
                            .map(|(text, col)| RichSeg { text: text.into(), color: col as i32 })
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect();
            app.set_preview_rich(ModelRc::new(VecModel::from(v)));
            app.set_preview_kind(2);
            plain
        }
        Output::Image(buf) => {
            app.set_preview_image(Image::from_rgba8(buf));
            app.set_preview_kind(3);
            String::new()
        }
        Output::Mono(text) => {
            app.set_preview_text(text.as_str().into());
            app.set_preview_kind(4);
            text
        }
        Output::Message(msg) => {
            app.set_preview_message(msg.as_str().into());
            app.set_preview_kind(5);
            msg
        }
    };
    app.set_preview_plain(plain.into());
}

type Shared = Rc<RefCell<State>>;

fn refresh_tree_model(app: &AppWindow, st: &mut State) {
    let flat = st.tree.flatten();
    st.rows = flat.iter().map(|r| r.node).collect();
    let items: Vec<TreeItem> = flat
        .into_iter()
        .map(|r| TreeItem {
            name: r.name.into(),
            depth: r.depth as i32,
            expanded: r.expanded,
            expandable: r.expandable,
            hidden: r.hidden,
        })
        .collect();
    app.set_tree_items(ModelRc::new(VecModel::from(items)));
    app.set_selected_tree(selected_row(st));
}

fn selected_row(st: &State) -> i32 {
    st.rows
        .iter()
        .position(|&n| n == st.selected_node)
        .map_or(-1, |p| p as i32)
}

fn refresh_file_model(app: &AppWindow, st: &mut State) {
    let keep = st.selected_file.map(|i| st.files[i].path.clone());
    files::sort(&mut st.files, st.sort);
    st.selected_file = keep.and_then(|p| st.files.iter().position(|f| f.path == p));
    let items: Vec<FileItem> = st
        .files
        .iter()
        .map(|f| FileItem {
            name: f.name.as_str().into(),
            ext: f.ext.as_str().into(),
            length: files::group_digits(f.len).into(),
            date: files::format_time(f.modified, "%y/%m/%d %H:%M:%S").into(),
        })
        .collect();
    let total: u64 = st.files.iter().map(|f| f.len).sum();
    app.set_file_summary(
        format!(
            "{} file{} · {} bytes",
            st.files.len(),
            if st.files.len() == 1 { "" } else { "s" },
            files::group_digits(total)
        )
        .into(),
    );
    app.set_file_items(ModelRc::new(VecModel::from(items)));
    app.set_selected_file(st.selected_file.map_or(-1, |i| i as i32));
}

/// `SelectedFolder` setter: update path/title and reload the file list.
fn select_node(app: &AppWindow, st: &mut State, worker: &PreviewWorker, node: usize) {
    st.selected_node = node;
    let path = st.tree.nodes[node].path.clone();
    app.set_selected_path(path.display().to_string().into());
    app.set_selected_tree(selected_row(st));
    app.invoke_scroll_tree_to(selected_row(st));
    st.files = files::list_files(&path);
    st.selected_file = None;
    refresh_file_model(app, st);
    app.invoke_reset_files_scroll();
    worker.request(app, None);
}

fn select_file(app: &AppWindow, st: &mut State, worker: &PreviewWorker, idx: Option<usize>) {
    st.selected_file = idx;
    let i = idx.map_or(-1, |i| i as i32);
    app.set_selected_file(i);
    app.invoke_scroll_files_to(i);
    request_preview(app, st, worker);
}

fn request_preview(app: &AppWindow, st: &State, worker: &PreviewWorker) {
    worker.request(app, st.selected_file.map(|i| (st.files[i].path.clone(), st.mode)));
}

fn toggle_node(app: &AppWindow, st: &mut State, worker: &PreviewWorker, node: usize) {
    if st.tree.nodes[node].expanded {
        st.tree.collapse(node);
        // Like a native tree: a selection hidden inside the collapsed branch moves up.
        if st.tree.is_ancestor(node, st.selected_node) {
            refresh_tree_model(app, st);
            select_node(app, st, worker, node);
            return;
        }
    } else {
        st.tree.expand(node);
    }
    refresh_tree_model(app, st);
}

/// `OnRefresh`: rebuild the tree from scratch and expand to the selected path.
fn rebuild_tree(app: &AppWindow, st: &mut State, worker: &PreviewWorker, target: &Path) {
    st.tree = FolderTree::new(Path::new("/"));
    let node = st.tree.expand_to(target);
    refresh_tree_model(app, st);
    select_node(app, st, worker, node);
}

fn show_toast(app: &AppWindow, st: &State, msg: impl Into<SharedString>) {
    app.set_toast(msg.into());
    let weak = app.as_weak();
    st.toast_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(3500), move || {
        if let Some(app) = weak.upgrade() {
            app.set_toast(SharedString::new());
        }
    });
}

/// Slint needs a concrete family name; ask fontconfig what "monospace" maps to.
fn system_monospace_font() -> Option<String> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", "monospace"])
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!name.is_empty()).then_some(name)
}

fn pick_start_folder()-> Option<PathBuf> {
    if let Some(arg) = std::env::args_os().nth(1) {
        return Some(PathBuf::from(arg));
    }
    let mut dialog = rfd::FileDialog::new().set_title("Select a folder to explore");
    if let Some(home) = std::env::var_os("HOME") {
        dialog = dialog.set_directory(home);
    }
    dialog.pick_folder()
}

/// `vista-explorer --slideshow [DIR]`: only the slide show. Without DIR the
/// previous session is restored (RestorePreviousSession), or a folder is asked.
fn run_slideshow_only(dir: Option<PathBuf>) -> anyhow::Result<()> {
    let (folder, index) = match dir {
        Some(d) => (d, None),
        None => match slideshow::load_session() {
            Some((f, i)) if f.is_dir() => (f, Some(i)),
            _ => match rfd::FileDialog::new().set_title("Select a folder for the slide show").pick_folder() {
                Some(f) => (f, None),
                None => return Ok(()),
            },
        },
    };
    slideshow::open(std::fs::canonicalize(&folder).unwrap_or(folder), index)?;
    slint::run_event_loop()?;
    slideshow::save_all();
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    if let Some(first) = args.next() {
        if first == "--slideshow" {
            return run_slideshow_only(args.next().map(PathBuf::from));
        }
    }

    let Some(start) = pick_start_folder() else {
        return Ok(()); // dialog cancelled
    };
    let start = std::fs::canonicalize(&start).unwrap_or(start);

    let app = AppWindow::new()?;
    if let Some(font) = system_monospace_font() {
        app.global::<Theme>().set_mono_font(font.into());
    }
    let worker = Rc::new(PreviewWorker::new(app.as_weak()));

    let state: Shared = Rc::new(RefCell::new(State {
        tree: FolderTree::new(Path::new("/")),
        rows: Vec::new(),
        selected_node: tree::ROOT,
        files: Vec::new(),
        selected_file: None,
        sort: SortMode::Alpha,
        mode: Mode::Preview,
        toast_timer: slint::Timer::default(),
    }));

    rebuild_tree(&app, &mut state.borrow_mut(), &worker, &start);

    // --- tree callbacks ---
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_tree_select(move |row| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(&node) = st.rows.get(row as usize) {
                if node != st.selected_node {
                    select_node(&app, &mut st, &worker, node);
                }
            }
        });
    }
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_tree_toggle(move |row| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(&node) = st.rows.get(row as usize) {
                toggle_node(&app, &mut st, &worker, node);
            }
        });
    }
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_tree_left(move || {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            let node = st.selected_node;
            let n = &st.tree.nodes[node];
            if n.expanded && n.expandable() {
                toggle_node(&app, &mut st, &worker, node);
            } else if let Some(parent) = n.parent {
                select_node(&app, &mut st, &worker, parent);
            }
        });
    }
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_tree_right(move || {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            let node = st.selected_node;
            if !st.tree.nodes[node].expanded {
                toggle_node(&app, &mut st, &worker, node);
            } else if let Some(&first) = st.tree.nodes[node].children.as_ref().and_then(|c| c.first()) {
                select_node(&app, &mut st, &worker, first);
            }
        });
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_tree_menu(move |row, action| {
            let app = weak.unwrap();
            let st = state.borrow();
            let Some(&node) = st.rows.get(row as usize) else { return };
            let path = st.tree.nodes[node].path.clone();
            let result = match action {
                0 => {
                    app.invoke_copy_to_clipboard(path.display().to_string().into());
                    show_toast(&app, &st, "Path copied to clipboard");
                    Ok(())
                }
                1 => actions::open_file_manager(&path),
                2 => actions::open_terminal(&path),
                3 => {
                    app.set_new_folder_parent(path.display().to_string().into());
                    app.invoke_open_new_folder(row);
                    Ok(())
                }
                4 => slideshow::open(path, None),
                _ => Ok(()),
            };
            if let Err(e) = result {
                show_toast(&app, &st, e.to_string());
            }
        });
    }
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_create_folder(move |row, name| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            let Some(&parent) = st.rows.get(row as usize) else { return };
            let parent_path = st.tree.nodes[parent].path.clone();
            match actions::create_folder(&parent_path, &name) {
                Ok(new_path) => {
                    st.tree.reload_children(parent);
                    st.tree.expand(parent);
                    let new_node = new_path
                        .file_name()
                        .and_then(|n| st.tree.child_named(parent, n))
                        .unwrap_or(parent);
                    refresh_tree_model(&app, &mut st);
                    select_node(&app, &mut st, &worker, new_node);
                }
                Err(e) => show_toast(&app, &st, e.to_string()),
            }
        });
    }

    // --- file list callbacks ---
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_file_select(move |i| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            if (i as usize) < st.files.len() && st.selected_file != Some(i as usize) {
                select_file(&app, &mut st, &worker, Some(i as usize));
            }
        });
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_file_command(move |cmd| {
            let app = weak.unwrap();
            let st = state.borrow();
            let Some(file) = st.selected_file.map(|i| &st.files[i]) else { return };
            if !file.path.exists() {
                return;
            }
            let result = match cmd.as_str() {
                "edit" => actions::open_in_editor(&file.path),
                "fork" => actions::open_default(&file.path),
                "show" => {
                    if app.get_preview_kind() == 3 {
                        app.set_image_overlay(true);
                    }
                    Ok(())
                }
                _ => Ok(()),
            };
            if let Err(e) = result {
                show_toast(&app, &st, e.to_string());
            }
        });
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_sort_changed(move |i| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            st.sort = if i == 1 { SortMode::Date } else { SortMode::Alpha };
            refresh_file_model(&app, &mut st);
            app.invoke_scroll_files_to(st.selected_file.map_or(-1, |i| i as i32));
        });
    }
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_mode_changed(move |i| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            st.mode = Mode::from_index(i);
            request_preview(&app, &st, &worker);
        });
    }

    // --- keyboard navigation ---
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_navigate(move |delta| {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            let step = |cur: Option<usize>, len: usize| -> Option<usize> {
                if len == 0 {
                    return None;
                }
                let cur = cur.map_or(if delta > 0 { -1 } else { len as i64 }, |c| c as i64);
                Some((cur + delta as i64).clamp(0, len as i64 - 1) as usize)
            };
            if app.get_active_pane() == 0 {
                let cur = st.rows.iter().position(|&n| n == st.selected_node);
                if let Some(row) = step(cur, st.rows.len()) {
                    let node = st.rows[row];
                    if node != st.selected_node {
                        select_node(&app, &mut st, &worker, node);
                    }
                }
            } else if let Some(i) = step(st.selected_file, st.files.len()) {
                if Some(i) != st.selected_file {
                    select_file(&app, &mut st, &worker, Some(i));
                }
            }
        });
    }
    {
        let (weak, state, worker) = (app.as_weak(), state.clone(), worker.clone());
        app.on_refresh(move || {
            let app = weak.unwrap();
            let mut st = state.borrow_mut();
            let target = st.tree.nodes[st.selected_node].path.clone();
            rebuild_tree(&app, &mut st, &worker, &target);
        });
    }
    {
        let weak = app.as_weak();
        app.on_toggle_fullscreen(move || {
            let app = weak.unwrap();
            let w = app.window();
            w.set_fullscreen(!w.is_fullscreen());
        });
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_start_slideshow(move || {
            let app = weak.unwrap();
            let st = state.borrow();
            // SlideShowCommand: slide show of the selected folder.
            if let Err(e) = slideshow::open(st.tree.nodes[st.selected_node].path.clone(), None) {
                show_toast(&app, &st, e.to_string());
            }
        });
    }
    {
        let (weak, state) = (app.as_weak(), state.clone());
        app.on_copy_preview(move || {
            let app = weak.unwrap();
            let text = app.get_preview_plain();
            let n = text.chars().count();
            app.invoke_copy_to_clipboard(text);
            show_toast(&app, &state.borrow(), format!("Copied {} characters", files::group_digits(n as u64)));
        });
    }

    // Scroll the auto-expanded selection into view once the list has a size.
    {
        let (weak, state) = (app.as_weak(), state.clone());
        slint::Timer::single_shot(Duration::from_millis(80), move || {
            if let Some(app) = weak.upgrade() {
                app.invoke_scroll_tree_to(selected_row(&state.borrow()));
            }
        });
    }


    app.run()?;
    slideshow::save_all();
    Ok(())
}
