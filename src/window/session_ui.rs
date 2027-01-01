//! Putting the view back: saving what the person was looking at, restoring it
//! when a roll is opened, and reopening the last roll at start.

use super::{Window, imp};
use crate::i18n::tr;
use crate::session::{self, RollSession, WindowSession};
use adw::prelude::*;
use adw::subclass::prelude::ObjectSubclassIsExt;
use nv_store::RollStore;
use std::collections::HashSet;
use std::path::Path;

/// Quiet time before a view change is written, so a run of clicks is one write.
const VIEW_SAVE_SECS: u32 = 2;
/// Hooks for running without a person: such a run neither reopens nor becomes the last roll.
const HEADLESS: [&str; 6] = ["NV_OPEN_FILE", "NV_IMPORT_FILES", "NV_EXPORT_DIR", "NV_AUTOSCAN", "NV_OPEN_DIALOGS", "NV_WINDOW_SIZE"];

fn headless() -> bool {
    HEADLESS.iter().any(|k| std::env::var_os(k).is_some())
}

/// Inspector page keys, in tab order.
pub(super) const PAGES: [&str; 4] = ["conversion", "tone", "detail", "scan"];

/// A saved zoom and centre, applied once the frame it belongs to is on the canvas.
#[derive(Clone)]
pub struct PendingView {
    pub index: u32,
    pub zoom: Option<f64>,
    pub centre: Option<[f64; 2]>,
}

/// Where the roll that was last at `root` is: there, or under another name in the same folder.
pub(super) fn last_roll_now(root: &Path, id: Option<&str>) -> Option<std::path::PathBuf> {
    let there = RollStore::open(root).ok();
    if there.as_ref().is_some_and(|s| id.is_none_or(|id| s.roll.id == id)) {
        return Some(root.to_owned());
    }
    id.and_then(|id| nv_store::find_roll(root.parent()?, id)).or_else(|| there.map(|_| root.to_owned()))
}

impl Window {
    /// The roll's view as it is now, with frames named by id.
    pub(super) fn roll_session(&self) -> RollSession {
        let imp = self.imp();
        let root = imp.roll_root.borrow().clone();
        let id_of = |idx: u32| self.frame_id(idx);
        let ids = |indices: &[u32]| indices.iter().filter_map(|i| id_of(*i)).collect::<Vec<_>>();
        let mut preview: Vec<u32> = imp.preview_view.borrow().iter().copied().collect();
        preview.sort_unstable();
        let mut raw: Vec<u32> = imp.raw_view.borrow().iter().copied().collect();
        raw.sort_unstable();
        let mut closed: Vec<u32> = imp.suggest_closed.borrow().iter().filter(|(r, _)| r.is_some() && *r == root).map(|(_, i)| *i).collect();
        closed.sort_unstable();
        let page = imp.inspector_stack.borrow().as_ref().and_then(|s| s.visible_child_name()).map(|n| n.to_string()).unwrap_or_default();
        // A saved view whose picture has not loaded yet is still the view.
        let (zoom, centre) = match imp.pending_view.borrow().as_ref() {
            Some(p) => (p.zoom, p.centre),
            None => (imp.zoom.get(), self.view_centre()),
        };
        RollSession {
            selected: ids(&self.selected_indices()),
            focused: self.selected().and_then(&id_of),
            preview_view: ids(&preview),
            as_scanned: ids(&raw),
            suggest_closed: ids(&closed),
            scope: match imp.scope.get() {
                imp::Scope::Roll => "roll",
                imp::Scope::Frame => "frame",
            }
            .to_owned(),
            zoom,
            // The centre means nothing while the picture fits the window.
            centre: centre.filter(|_| zoom.is_some()),
            page,
            curve_channel: imp.curve_channel.get(),
            wheel_region: imp.wheel_region.get(),
            film_points: {
                let frame_ids: Vec<String> = imp.roll.borrow().as_ref().map(|r| r.frames.iter().map(|f| f.id.clone()).collect()).unwrap_or_default();
                super::film_curve_ui::keep_points(imp.film_points.borrow().clone(), &frame_ids)
            },
        }
    }

    /// Write the roll's view into its folder. A failed write only logs, like the undo history.
    pub(super) fn save_roll_session(&self, root: &Path) {
        if let Err(e) = session::save_roll(root, &self.roll_session()) {
            eprintln!("nv: could not save the view: {e}");
        }
    }

    /// Write the view of the open roll, if one is open.
    pub(super) fn save_view_now(&self) {
        self.follow_roll();
        let root = self.imp().roll_root.borrow().clone();
        if let Some(root) = root {
            self.save_roll_session(&root);
        }
    }

    /// Write the view a little later: a run of selection or page changes is one write.
    pub(super) fn schedule_view_save(&self) {
        if let Some(id) = self.imp().view_save_id.take() {
            id.remove();
        }
        let weak = self.downgrade();
        let id = glib::timeout_add_seconds_local_once(VIEW_SAVE_SECS, move || {
            if let Some(win) = weak.upgrade() {
                // The source is gone once it has fired; drop the handle without removing it.
                let _ = win.imp().view_save_id.take();
                win.save_view_now();
            }
        });
        *self.imp().view_save_id.borrow_mut() = Some(id);
    }

    /// Drop a view write that has not happened yet. The caller saves the view itself.
    pub(super) fn cancel_view_save(&self) {
        if let Some(id) = self.imp().view_save_id.take() {
            id.remove();
        }
    }

    /// Put back the view saved with the open roll. Ids that no longer exist are skipped. With no
    /// usable selection the first frame stays selected, as for a new roll.
    pub(super) fn apply_roll_session(&self, saved: &RollSession) {
        let imp = self.imp();
        let frames: Vec<(String, u32)> = imp.roll.borrow().as_ref().map(|r| r.frames.iter().map(|f| (f.id.clone(), f.index)).collect()).unwrap_or_default();
        let index_of = |id: &str| frames.iter().find(|(f, _)| f.as_str() == id).map(|(_, i)| *i);

        let mut selected: Vec<u32> = Vec::new();
        for idx in saved.selected.iter().filter_map(|id| index_of(id)) {
            if !selected.contains(&idx) {
                selected.push(idx);
            }
        }
        let root = imp.roll_root.borrow().clone();
        // The fit's points come back with the roll, and points of frames that are gone are dropped.
        let frame_ids: Vec<String> = frames.iter().map(|(id, _)| id.clone()).collect();
        imp.film_points.replace(super::film_curve_ui::keep_points(saved.film_points.clone(), &frame_ids));
        let closed: Vec<u32> = saved.suggest_closed.iter().filter_map(|id| index_of(id)).collect();
        imp.suggest_closed.borrow_mut().extend(closed.into_iter().map(|idx| (root.clone(), idx)));
        let preview: HashSet<u32> = saved.preview_view.iter().filter_map(|id| index_of(id)).collect();
        imp.preview_view.replace(preview);
        let raw: HashSet<u32> = saved.as_scanned.iter().filter_map(|id| index_of(id)).collect();
        imp.raw_view.replace(raw);

        let first = selected.first().copied().or_else(|| frames.first().map(|(_, i)| *i));
        let Some(first) = first else { return };
        if selected.is_empty() {
            selected.push(first);
        }
        let focus = saved.focused.as_deref().and_then(index_of).filter(|f| selected.contains(f)).unwrap_or(first);

        self.set_selection(selected.clone(), Some(focus));
        self.sync_list_selection();
        // Several frames keep the Frame scope, which set_selection has just chosen.
        let buttons = imp.scope_buttons.borrow().clone();
        if let (Some((roll_btn, frame_btn)), 1) = (buttons, selected.len()) {
            if saved.scope == "roll" { roll_btn.set_active(true) } else { frame_btn.set_active(true) }
        }

        // The picture is loaded asynchronously: its zoom waits for it.
        let zoom = session::clamp_zoom(saved.zoom);
        let centre = session::clamp_centre(saved.centre);
        *imp.pending_view.borrow_mut() = zoom.map(|_| PendingView { index: focus, zoom, centre });
        self.load_selected_frame(focus);

        // Tab buttons carry the state; setting one also sets the value it stands for.
        if let Some(page) = PAGES.iter().position(|p| *p == saved.page) {
            let tab = imp.inspector_tabs.borrow().get(page).cloned();
            if let Some(tab) = tab {
                tab.set_active(true);
            }
        }
        let curve = imp.curve_tabs.borrow().get(usize::from(saved.curve_channel)).cloned();
        if let Some(tab) = curve {
            tab.set_active(true);
        }
        let wheel = imp.wheel_tabs.borrow().get(saved.wheel_region).cloned();
        if let Some(tab) = wheel {
            tab.set_active(true);
        }
    }

    /// Apply the saved zoom once its frame's picture is on the canvas.
    pub(super) fn apply_pending_view(&self, idx: u32) {
        let pending = {
            let mut pending = self.imp().pending_view.borrow_mut();
            if pending.as_ref().is_some_and(|p| p.index == idx) { pending.take() } else { None }
        };
        if let Some(p) = pending {
            self.show_view(p.zoom, p.centre);
        }
    }

    /// Drop a saved zoom that waits for another frame.
    pub(super) fn drop_pending_view_unless(&self, idx: Option<u32>) {
        let mut pending = self.imp().pending_view.borrow_mut();
        if pending.as_ref().is_some_and(|p| Some(p.index) != idx) {
            *pending = None;
        }
    }

    /// Record the window's size, maximised state and panels for the next launch. A panel that a
    /// narrow window has collapsed keeps the value saved before.
    pub(super) fn save_window_session(&self) {
        if headless() {
            return;
        }
        let imp = self.imp();
        let previous = session::load_window();
        let frames_shown = match imp.outer_split.borrow().as_ref() {
            Some(split) if !split.is_collapsed() => Some(split.shows_sidebar()),
            _ => previous.frames_shown,
        };
        let inspector_shown = match imp.inner_split.borrow().as_ref() {
            Some(split) if !split.is_collapsed() => Some(split.shows_sidebar()),
            _ => previous.inspector_shown,
        };
        // Not the present size: GTK keeps this one as it was before maximising,
        // and counts the shadow the way setting it does.
        let (width, height) = self.default_size();
        let id = imp.roll.borrow().as_ref().map(|r| r.id.clone());
        let (last_roll, last_roll_id) = match imp.roll_root.borrow().clone() {
            Some(root) => (Some(root), id),
            None => (previous.last_roll, previous.last_roll_id),
        };
        let session = WindowSession { last_roll, last_roll_id, width, height, maximised: self.is_maximized(), frames_shown, inspector_shown };
        if let Err(e) = session::save_window(&session) {
            eprintln!("nv: could not save the window: {e}");
        }
    }

    /// At start, reopen the roll that was open last time. Skipped for the headless hooks and
    /// while the guide opens. A roll that cannot be read gets a toast, not an error dialog.
    pub fn reopen_last_roll(&self) {
        if headless() || self.should_show_guide() {
            return;
        }
        let last = session::load_window();
        let Some(root) = last.last_roll else { return };
        match last_roll_now(&root, last.last_roll_id.as_deref()) {
            Some(root) => self.open_roll_at(&root),
            None => self.show_toast(tr("The last roll could not be found")),
        }
    }
}
