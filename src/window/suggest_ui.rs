//! The bar over the picture that offers a correction the picture seems to
//! need. It never applies one by itself.

use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::ObjectSubclassIsExt;
use nv_process::ProcessParams;
use nv_process::settings::Settings;
use nv_process::suggest::{ColourFix, Suggestion, accept_colour, suggest};

use super::Window;
use super::history::Scope;
use crate::i18n::tr;

/// Long enough that dragging a slider does not measure at every step.
const SETTLE: Duration = Duration::from_millis(250);

/// A frame of a roll: what a dismissal is remembered against.
pub type FrameKey = (Option<std::path::PathBuf>, u32);

/// What the bar offers, for which frame, and the settings it was found under.
pub struct Offer {
    pub key: FrameKey,
    pub params: ProcessParams,
    pub found: Suggestion,
}

pub struct SuggestBar {
    pub bar: gtk::Revealer,
    pub text: gtk::Label,
    pub apply: gtk::Button,
    pub dismiss: gtk::Button,
}

fn wording(s: Suggestion) -> &'static str {
    match (s.colour, s.levels) {
        (Some(ColourFix::CorrectKodachrome), true) => tr("This looks like uncorrected Kodachrome. Correct its colours and set the levels?"),
        (Some(ColourFix::CorrectKodachrome), false) => tr("This looks like uncorrected Kodachrome. Correct its colours?"),
        (Some(ColourFix::NotKodachrome), true) => tr("This does not look like Kodachrome. Treat it as an ordinary slide and set the levels?"),
        (Some(ColourFix::NotKodachrome), false) => tr("This does not look like Kodachrome. Treat it as an ordinary slide?"),
        (None, _) => tr("The levels of this picture have not been set. Set them automatically?"),
    }
}

impl Window {
    pub(super) fn build_suggest_bar(&self) -> gtk::Revealer {
        let row = gtk::Box::builder().spacing(8).css_classes(["toolbar", "background"]).build();
        let text = gtk::Label::builder().wrap(true).xalign(0.0).hexpand(true).margin_start(6).build();
        let apply = gtk::Button::builder().label(tr("Apply")).valign(gtk::Align::Center).css_classes(["suggested-action"]).build();
        let dismiss = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(tr("Dismiss")).valign(gtk::Align::Center).css_classes(["flat"]).build();
        row.append(&text);
        row.append(&apply);
        row.append(&dismiss);
        let weak = self.downgrade();
        apply.connect_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                win.accept_suggestion();
            }
        });
        let weak = self.downgrade();
        dismiss.connect_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                win.close_suggestion();
            }
        });
        let bar = gtk::Revealer::builder().child(&row).build();
        self.imp().suggest_bar.replace(Some(SuggestBar { bar: bar.clone(), text, apply, dismiss }));
        bar
    }

    fn suggestion_key(&self) -> FrameKey {
        (self.imp().roll_root.borrow().clone(), self.selected().unwrap_or(0))
    }

    /// Take the bar away, and any measurement still running with it.
    pub(super) fn hide_suggestion(&self) {
        let imp = self.imp();
        imp.suggest_gen.set(imp.suggest_gen.get() + 1);
        imp.suggestion.replace(None);
        if let Some(b) = imp.suggest_bar.borrow().as_ref() {
            b.bar.set_reveal_child(false);
        }
    }

    /// Not again for this frame while the application runs.
    fn close_suggestion(&self) {
        let offer = self.imp().suggestion.take();
        if let Some(offer) = offer {
            self.imp().suggest_closed.borrow_mut().insert(offer.key);
            self.schedule_view_save();
        }
        self.hide_suggestion();
    }

    /// Measure the picture on screen once it has settled, off the UI thread.
    pub(super) fn schedule_suggestion(&self) {
        let imp = self.imp();
        let key = self.suggestion_key();
        // What is on show was found on another frame or under other settings.
        let stale = match (imp.suggestion.borrow().as_ref(), imp.proc_params.borrow().as_ref()) {
            (Some(offer), Some(now)) => offer.key != key || !Settings::diff(&offer.params, now).is_empty(),
            (offer, _) => offer.is_some(),
        };
        if stale {
            self.hide_suggestion();
        }
        let generation = imp.suggest_gen.get() + 1;
        imp.suggest_gen.set(generation);
        // The levels belong to one picture, and with several frames selected
        // every edit goes to all of them.
        if self.selected_indices().len() > 1 || imp.suggest_closed.borrow().contains(&key) {
            return;
        }
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            glib::timeout_future(SETTLE).await;
            let Some((proxy, params, preview)) = weak.upgrade().filter(|w| w.imp().suggest_gen.get() == generation).and_then(|w| {
                let (proxy, params) = (w.imp().proxy.borrow().clone()?, w.imp().proc_params.borrow().clone()?);
                Some((proxy, params, w.imp().preview_ready.get()))
            }) else {
                return;
            };
            let measured = params.clone();
            let params = super::film_curve_ui::for_render(params, preview);
            let Ok(found) = gio::spawn_blocking(move || suggest(&proxy, &params)).await else { return };
            let Some(win) = weak.upgrade().filter(|w| w.imp().suggest_gen.get() == generation) else { return };
            if found.is_empty() {
                win.hide_suggestion();
                return;
            }
            if let Some(b) = win.imp().suggest_bar.borrow().as_ref() {
                b.text.set_label(wording(found));
                b.bar.set_reveal_child(true);
            }
            win.imp().suggestion.replace(Some(Offer { key, params: measured, found }));
        });
    }

    /// The colour goes where edits go now, the roll or the frame: a roll is
    /// one film. The levels are always this frame's own, because they are
    /// measured on this picture and would be wrong for the next.
    fn accept_suggestion(&self) {
        let imp = self.imp();
        let Some((key, found)) = imp.suggestion.borrow().as_ref().map(|o| (o.key.clone(), o.found)) else { return };
        let (Some(proxy), Some(params)) = (imp.proxy.borrow().clone(), imp.proc_params.borrow().clone()) else { return };
        if key != self.suggestion_key() || self.selected_indices().len() > 1 {
            self.hide_suggestion();
            return;
        }
        // Undoing it is an answer too: do not ask again.
        self.close_suggestion();
        let mut now = params;
        if let Some(fix) = found.colour {
            now = accept_colour(&now, fix);
            self.commit_params_in(now.clone(), imp.scope.get());
        }
        if found.levels {
            now.tone = nv_process::auto_tone(&proxy, &super::film_curve_ui::for_render(now.clone(), imp.preview_ready.get()));
            self.commit_params_in(now, Scope::Frame);
        }
    }
}
