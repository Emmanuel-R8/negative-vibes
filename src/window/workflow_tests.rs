//! GTK integration test. The app here has no worker; synthetic SANE events
//! exercise the real UI, TIFF writers and asynchronous frame loader.
use super::*;
use std::time::{Duration, Instant};

#[track_caller]
pub(super) fn wait_for(ready: impl Fn() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(45), "UI did not settle");
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn snapshot(widget: &impl IsA<gtk::Window>, name: &str) {
    let Some(dir) = std::env::var_os("NV_UI_SNAPSHOTS") else { return };
    let widget = widget.upcast_ref::<gtk::Window>();
    let start = Instant::now();
    wait_for(|| start.elapsed() > Duration::from_millis(220));
    let image = gtk::WidgetPaintable::new(Some(widget));
    let shot = gtk::Snapshot::new();
    image.snapshot(&shot, f64::from(widget.width()), f64::from(widget.height()));
    if let Some(node) = shot.to_node() {
        let texture = widget.renderer().unwrap().render_texture(&node, None);
        texture.save_to_png(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

pub(super) fn feed_image(win: &Window, value: u8) {
    win.handle_scan_event(ScanEvent::ScanStarted { width_px: 96, height_px: Some(64), bytes_per_line: 96 * 3, depth: 8, channels: 3 });
    win.handle_scan_event(ScanEvent::DataChunk { offset: 0, data: vec![value; 96 * 64 * 3] });
}

#[test]
#[ignore = "Needs a GTK display: run with xvfb-run and dbus-run-session"]
fn edit_selection_during_scan_and_switch_rolls() {
    adw::init().unwrap();
    let app = gtk::Application::builder().application_id("io.github.cschalle.NegativeVibes.UITest").flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.register(None::<&gio::Cancellable>).unwrap();
    for name in ["preview", "scan", "cancel-scan"] {
        app.add_action(&gio::SimpleAction::new(name, None));
    }
    let win = Window::new(&app);
    let imp = win.imp();
    imp.scan_state.replace(imp::ScanUiState::Ready { device_name: "test:0".into() });
    imp.prefs.borrow_mut().completion_sound = false;
    imp.google_token_checked.set(true);
    let dir = std::env::temp_dir().join(format!("nv-window-{}", glib::uuid_string_random()));
    assert!(win.create_named_roll(&dir, "Estiu", false));
    let old = imp.roll_root.borrow().clone().unwrap();
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.after_scan = false;
    win.present();
    // Let libadwaita apply its responsive breakpoints before the test
    // starts toggling sidebars or feeding synthetic acquisition events.
    let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = ticks.clone();
    win.add_tick_callback(move |_, _| {
        count.set(count.get() + 1);
        if count.get() >= 2 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
    });
    wait_for(|| ticks.get() >= 2);
    imp.scanner_name.replace("Plustek OpticFilm 8200i".into());
    snapshot(&win, "start");
    let type_row = imp.image_type_row.borrow().clone().unwrap();
    let shown_profile = || win.film_profile_list()[imp.profile_row.borrow().as_ref().unwrap().selected() as usize].id.clone();
    type_row.set_selected(3);
    assert_eq!((win.effective_params(1).profile.id, shown_profile()), ("generic-positive".into(), "generic-positive".into()), "a Kodachrome is a slide");
    type_row.set_selected(0);
    assert_eq!((win.effective_params(1).profile.id, shown_profile()), ("generic-colour-negative".into(), "generic-colour-negative".into()));
    type_row.set_selected(1);
    assert_eq!(win.effective_params(1).image_type, nv_process::params::ImageType::BwNegative);
    assert_eq!(win.effective_params(1).profile.id, "generic-bw-negative");
    // The whole film profile, so editing it later leaves this roll alone.
    let film = imp.roll.borrow().as_ref().unwrap().settings.process.film.clone();
    assert_eq!(film.map(|f| f.id), Some(win.effective_params(1).profile.id));
    for idx in 1..=3 {
        win.start_preview();
        assert_eq!(imp.scan_target.get(), Some(idx));
        feed_image(&win, 20 * idx as u8);
        if idx == 3 {
            win.select_frame(1);
            wait_for(|| win.has_image());
        }
        win.handle_scan_event(ScanEvent::ScanDone);
        wait_for(|| !imp.busy.get());
        if idx == 3 {
            assert_eq!(win.selected(), Some(1));
            win.select_frame(3);
            wait_for(|| win.has_image());
        }
        assert!(imp.preview_ready.get());
        win.start_final_scan();
        assert_eq!(imp.scan_target.get(), Some(idx));
        feed_image(&win, 30 * idx as u8);
        if idx == 3 {
            let list = imp.frame_list.borrow().clone().unwrap();
            assert!(list.is_sensitive());
            assert!(!list.activates_on_single_click());
            win.select_frame(1);
            wait_for(|| win.has_image());
            assert_eq!(win.selected_indices(), [1]);
            let mut first = imp.proc_params.borrow().clone().unwrap();
            first.conversion.exposure = 0.5;
            win.commit_params(first);
            win.handle_scan_event(ScanEvent::Progress(0.75));
            assert_eq!(win.effective_params(1).conversion.exposure, 0.5);
            assert_ne!(win.effective_params(3).conversion.exposure, 0.5);
            assert_eq!(imp.scan_target.get(), Some(3));
            list.select_row(Some(&list.row_at_index(1).unwrap()));
            assert_eq!(win.selected_indices(), [1, 2]);
            wait_for(|| win.has_image());
            assert!(!win.create_named_roll(&dir, "Busy", false));
            rotate_from_context_menu(&win);
            assert_eq!([win.orientation_of(1).rotation, win.orientation_of(2).rotation, win.orientation_of(3).rotation], [1, 1, 0]);
            let mut params = imp.proc_params.borrow().clone().unwrap();
            params.conversion.exposure = 1.25;
            win.commit_params(params);
            for i in [1, 2] {
                assert_eq!(win.effective_params(i).conversion.exposure, 1.25);
            }
            assert_ne!(win.effective_params(3).conversion.exposure, 1.25);
            win.do_undo();
            assert_eq!(win.effective_params(1).conversion.exposure, 0.5);
            assert_ne!(win.effective_params(2).conversion.exposure, 1.25);
            win.do_undo();
            assert_eq!(win.orientation_of(1).rotation, 0);
            win.do_redo();
            win.do_redo();
            assert_eq!(win.orientation_of(2).rotation, 1);
            assert_eq!(win.effective_params(1).conversion.exposure, 1.25);
            snapshot(&win, "scanning");
        }
        let first = imp.thumb_widgets.borrow()[&1].corrected.0.clone();
        win.handle_scan_event(ScanEvent::ScanDone);
        wait_for(|| !imp.busy.get());
        if idx == 3 {
            assert_eq!(imp.thumb_widgets.borrow()[&1].corrected.0, first);
            assert_eq!(imp.scan_target.get(), None);
        }
    }
    assert_eq!(win.selected_indices(), [1, 2]);
    assert_eq!(imp.frame_list.borrow().as_ref().unwrap().selected_rows().len(), 2);
    assert!(!imp.preview_ready.get());
    check_metadata(&win);
    check_mixed_locations(&win);
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.folder = Some(dir.join("exports"));
    imp.prefs.borrow_mut().open_after_export = false;
    win.queue_export(&[1, 2]);
    assert!(win.create_named_roll(&dir, "Estiu", false));
    wait_for(|| imp.export_jobs.borrow().iter().all(|job| matches!(job.state, super::export::JobState::Done(_))));
    assert_eq!(RollStore::open(&old).unwrap().exports().len(), 2);
    assert!(RollStore::open(imp.roll_root.borrow().as_ref().unwrap()).unwrap().exports().is_empty());
    assert_ne!(imp.roll_root.borrow().as_ref(), Some(&old));
    assert!(!win.has_image());
    assert!(win.selected_indices().is_empty());
    assert!(imp.roll.borrow().as_ref().unwrap().frames.is_empty());
    let saved = RollStore::open(&old).unwrap();
    for f in &saved.roll.frames {
        let buf = nv_store::RawReader::read(&saved.raw_path(&f.raw.as_ref().unwrap().filename)).unwrap();
        assert_eq!(buf.as_bytes()[0], f.index as u8 * 30);
    }
    win.open_roll_at(&old);
    wait_for(|| win.has_image());
    assert_eq!(win.orientation_of(1).rotation, 1);
    assert_eq!(win.effective_params(2).conversion.exposure, 1.25);
    assert_eq!(win.orientation_of(3).rotation, 0);
    assert_eq!(win.frame_metadata(1, &win.export_settings()).1.scanner, "Plustek OpticFilm 8200i");
    // The roll reopens with its saved selection of two frames, and copy-look needs one.
    win.select_frame(1);
    wait_for(|| win.has_image());
    gio::prelude::ActionGroupExt::activate_action(&win, "copy-look", None);
    win.select_frame(3);
    wait_for(|| win.has_image());
    gio::prelude::ActionGroupExt::activate_action(&win, "paste-look", None);
    assert_eq!(win.effective_params(3).conversion.exposure, 1.25);
    assert_eq!(win.orientation_of(3).rotation, 0);
    gio::prelude::ActionGroupExt::activate_action(&win, "lock-film-base", None);
    assert!(win.effective_params(2).conversion.film_base.is_some());
    check_immich_queue(&win);
    if let Some(split) = imp.inner_split.borrow().as_ref() {
        split.set_show_sidebar(true);
    }
    check_session(&win);
    check_sides(&win);
    snapshot(&win, "editing");
    for name in ["immich", "new-roll", "rename-roll", "rename-frame", "selection-metadata", "metadata", "export", "preferences"] {
        gio::prelude::ActionGroupExt::activate_action(&win, name, None);
        let dialogs = gtk::Window::list_toplevels();
        for dialog in dialogs.iter().filter_map(|w| w.downcast_ref::<gtk::Window>()) {
            if dialog.transient_for().is_some() && dialog.is_visible() {
                snapshot(dialog, name);
                dialog.close();
            }
        }
    }
    check_shared_raw(&win);
    check_scanner_picker(&win);
    // Two actual Plustek negatives supplied with the project, in a fresh
    // named roll. This also covers importing into a just-created directory.
    assert!(win.create_named_roll(&dir, "Tulipes", false));
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/plustek8200i");
    win.import_raw_files(vec![samples.join("tulip-600.pnm"), samples.join("tulip-600-repeat.pnm")]);
    wait_for(|| !imp.busy.get() && win.has_image() && imp.thumbs.borrow().len() == 2);
    assert_eq!(win.roll_name(), "Tulipes");
    gio::prelude::ActionGroupExt::activate_action(&win, "select-all-frames", None);
    assert_eq!(win.selected_indices(), [1, 2]);
    assert!(win.frame_metadata(2, &win.export_settings()).0.scanner.is_empty());
    assert_eq!(win.effective_params(1).image_type, nv_process::params::ImageType::ColourNegative);
    wait_for(|| imp.histogram.borrow().is_some() && !imp.render_busy.get());
    assert!(imp.canvas_picture.borrow().as_ref().unwrap().paintable().is_some());
    assert!(imp.last_rgb.borrow().2.len() > 300_000);
    snapshot(&win, "tulipes");
    check_sides(&win);
    check_dust_pair_export(&win);
    check_export_format_rows(&win);
    super::batch::check_advance_buttons(&win);
    check_infrared_guard(&win);
    check_suggestions(&win);
    check_measure(&win);
    check_film_curve(&win);
    check_default_export_folder(&win);
    check_automatic_curve(&win);
    check_kodachrome_film(&win);
    check_automatic_restore(&win);
    check_light_balance(&win);
    check_name_default(&win);
    win.close();
    std::fs::remove_dir_all(dir).unwrap();
}

fn check_dust_pair_export(win: &Window) {
    let imp = win.imp();
    let dir = imp.roll_root.borrow().clone().unwrap().join("retouch");
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.folder = Some(dir.clone());
    let settings = win.export_settings();
    let switch = |dialog: &gtk::Window, name: &str| find(dialog, &|r: &adw::SwitchRow| r.title() == tr(name)).unwrap();
    let button = |dialog: &gtk::Window| find(dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Export"))).unwrap();
    // Only the first input has a matching infrared file. Never substitute
    // software silently for the second member of a mixed selection.
    let dialog = show_dialog(win, "export");
    switch(&dialog, "Photo and dust mask").set_active(true);
    assert!(!button(&dialog).is_sensitive());
    dialog.close();

    imp.roll.borrow_mut().as_mut().unwrap().frame_mut(2).unwrap().overrides.dust_method = Some(nv_process::DustMethod::Software);
    let dialog = show_dialog(win, "export");
    switch(&dialog, "Send to Google Photos").set_active(true);
    switch(&dialog, "Send this export to Immich").set_active(true);
    set_field(&dialog, "File Name", "photo-{frame}");
    switch(&dialog, "Photo and dust mask").set_active(true);
    assert!(button(&dialog).is_sensitive());
    snapshot(&dialog, "dust-pair");
    let first = imp.export_jobs.borrow().len();
    button(&dialog).emit_clicked();
    assert_eq!(win.export_settings(), settings);
    assert_eq!(imp.export_jobs.borrow().len(), first + 2);
    wait_for(|| !win.exports_active());
    for job in &imp.export_jobs.borrow()[first..] {
        assert!(job.spec.is_none() && job.immich.is_none() && !job.settings.google_photos);
        let super::export::JobState::Done(photo) = &job.state else { panic!("{:?}", job.state) };
        assert!(photo.starts_with(&dir) && photo.is_file());
        assert!(photo.with_file_name(format!("photo-{}-dust-mask.png", job.frame)).is_file());
    }
    imp.roll.borrow_mut().as_mut().unwrap().frame_mut(2).unwrap().overrides.dust_method = None;
}

/// The bar offers a correction, applies it only when asked, and stays away
/// once answered. Taking a scanner profile off has to survive reloading.
/// The export window shows only what applies to the format, and a look at JPEG does not
/// turn a 16-bit PNG into an 8-bit one.
fn check_export_format_rows(win: &Window) {
    let before = win.export_settings();
    {
        let mut roll = win.imp().roll.borrow_mut();
        let export = &mut roll.as_mut().unwrap().settings.export;
        export.format = nv_export::ExportFormat::Png;
        export.bit_depth = 16;
    }
    let dialog = show_dialog(win, "export");
    let row = |name: &str| find(&dialog, &|r: &adw::ComboRow| r.title() == tr(name)).unwrap();
    let quality = find(&dialog, &|r: &adw::SpinRow| r.title() == tr("Quality")).unwrap();
    let (format, depth, compression) = (row("Format"), row("Bit Depth"), row("Compression"));
    let shown = || (depth.get_visible(), compression.get_visible(), quality.get_visible());
    assert_eq!(shown(), (true, false, false), "PNG");
    assert_eq!(format.subtitle().unwrap(), tr("Lossless: every pixel is kept exactly"));
    snapshot(&dialog, "export-png");
    format.set_selected(1);
    assert_eq!(shown(), (false, false, true), "JPEG");
    format.set_selected(2);
    assert_eq!((shown(), depth.selected()), ((true, false, false), 1), "back to a 16-bit PNG");
    format.set_selected(0);
    assert_eq!(shown(), (true, true, false), "TIFF");
    format.set_selected(3);
    assert_eq!(shown(), (false, false, false), "DNG");
    format.set_selected(1);
    depth.set_selected(0);
    row("Preset").set_selected(2);
    assert_eq!((format.selected(), depth.selected(), shown()), (2, 1, (true, false, false)), "Lossless archive as PNG");
    row("Preset").set_selected(1);
    assert_eq!((format.selected(), depth.selected(), compression.selected()), (0, 1, 2), "Lossless archive as TIF");
    dialog.close();
    win.imp().roll.borrow_mut().as_mut().unwrap().settings.export = before;
}

fn check_suggestions(win: &Window) {
    use nv_process::params::ImageType;
    let imp = win.imp();
    win.set_scope(history::Scope::Frame);
    win.select_only(Some(1));
    let mut start = imp.proc_params.borrow().clone().unwrap();
    start.image_type = ImageType::Kodachrome;
    start.tone = ToneParams::default();
    let line = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let ramp: Vec<f32> = (0..256).map(|i| i as f32 / 255.0).collect();
    start.input = Some(nv_process::InputProfile { name: "wrong film".into(), matrix: line, trc: [ramp.clone(), ramp.clone(), ramp] });
    win.commit_params(start);
    assert!(win.effective_params(1).input.is_some());

    // A neutral ramp as Kodachrome records it, dark enough to need levels.
    let load = || {
        let mut buf = nv_image::FrameBuf::new(96, Some(64), 8, 3);
        let row: Vec<u8> = (0..96).flat_map(|x| [0.888f32, 1.0, 0.687].map(|s| ((0.02 * 15f32.powf(x as f32 / 95.0)).powf(s) * 255.0) as u8)).collect();
        for _ in 0..64 {
            buf.append(&row);
        }
        win.load_frame_buf_for_test(buf);
    };
    let bar = imp.suggest_bar.borrow().as_ref().map(|b| (b.bar.clone(), b.apply.clone(), b.dismiss.clone())).unwrap();
    let settle = || {
        let start = Instant::now();
        wait_for(|| start.elapsed() > Duration::from_millis(900));
    };
    load();
    wait_for(|| bar.0.reveals_child());
    assert_eq!(win.effective_params(1).tone, ToneParams::default(), "applied without being asked");
    // Not with several frames selected, whose edits go to all of them.
    win.set_selection(vec![1, 2], Some(1));
    assert!(!bar.0.reveals_child());
    settle();
    assert!(!bar.0.reveals_child(), "offered to a selection");
    win.select_only(Some(1));
    wait_for(|| bar.0.reveals_child());
    // Nor over another frame, even if its measurement was under way.
    let other = win.effective_params(2);
    load();
    win.select_only(Some(2));
    win.clear_canvas();
    settle();
    assert!(!bar.0.reveals_child(), "offered on the wrong frame");
    assert_eq!(serde_json::to_string(&other.tone).unwrap(), serde_json::to_string(&win.effective_params(2).tone).unwrap());
    win.select_only(Some(1));
    win.load_params_for(Some(1));
    load();
    wait_for(|| bar.0.reveals_child());
    snapshot(win, "suggestion");
    bar.1.emit_clicked();
    let fixed = win.effective_params(1);
    assert!(fixed.image_type == ImageType::Kodachrome && fixed.input.is_none() && fixed.conversion.cast_removal == 1.0);
    assert_ne!(fixed.tone, ToneParams::default());
    load();
    settle();
    assert!(imp.proc_params.borrow().as_ref().unwrap().input.is_none(), "the profile came back");
    assert!(!bar.0.reveals_child());

    // Undoing it is an answer: the picture is as it was and nothing asks again.
    win.do_undo();
    win.do_undo();
    assert!(win.effective_params(1).input.is_some());
    settle();
    assert!(!bar.0.reveals_child(), "asked again after an undo");

    imp.suggest_closed.borrow_mut().clear();
    load();
    wait_for(|| bar.0.reveals_child());
    bar.2.emit_clicked();
    load();
    settle();
    assert!(!bar.0.reveals_child(), "asked again after being dismissed");

    // On a preview the roll's curve is left out of the picture, never out of the settings.
    let curve = Some(nv_process::film_colour::FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None });
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.film_curve = curve;
    win.load_params_for(Some(1));
    imp.suggest_closed.borrow_mut().clear();
    load();
    imp.preview_ready.set(true);
    win.schedule_suggestion();
    wait_for(|| bar.0.reveals_child());
    settle();
    win.schedule_suggestion();
    assert!(bar.0.reveals_child(), "a suggestion on a preview withdrew itself");
    bar.1.emit_clicked();
    assert_eq!(win.effective_params(1).conversion.film_curve, curve, "accepting a suggestion took the curve off");
    assert_eq!(imp.roll.borrow().as_ref().unwrap().settings.process.film_curve, curve);
    let shown = super::film_curve_ui::for_render(imp.proc_params.borrow().clone().unwrap(), true);
    let expected = nv_process::auto_tone(imp.proxy.borrow().as_ref().unwrap(), &shown);
    win.auto_levels();
    assert_eq!(imp.proc_params.borrow().as_ref().unwrap().tone, expected, "Auto Levels measures the picture shown");
    assert_eq!(win.effective_params(1).conversion.film_curve, curve);
    imp.preview_ready.set(false);
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.film_curve = None;
    win.load_params_for(Some(1));
}

/// A scanner and an imported four-channel file both offer IR. Film type
/// must still gate acquisition and detection independently of the editor.
fn check_infrared_guard(win: &Window) {
    use nv_process::{DustMethod, params::ImageType};
    let imp = win.imp();
    assert_eq!(win.ensure_roll_and_frame(false), Some(1));
    win.set_scope(history::Scope::Frame);
    let mut buf = nv_image::FrameBuf::new(96, Some(64), 8, 4);
    buf.append(&[150; 96 * 64 * 4]);
    win.load_frame_buf_for_test(buf);
    let film = imp.image_type_row.borrow().clone().unwrap();
    let ir = imp.ir_row.borrow().clone().unwrap();
    let method = imp.dust_method_row.borrow().clone().unwrap();
    let mode = imp.dust_mode_row.borrow().clone().unwrap();
    let note = imp.dust_note_row.borrow().clone().unwrap();
    let toast = || imp.notification.borrow().as_ref().unwrap().title().unwrap();
    ir.set_active(true);
    assert!(win.scan_with_ir() && ir.is_sensitive() && mode.is_sensitive());
    // Slides record infrared; only E-6 ones find dust in it.
    for (index, kind, detects) in [(2, ImageType::Positive, true), (3, ImageType::Kodachrome, false)] {
        film.set_selected(index);
        assert_eq!(win.effective_params(1).image_type, kind);
        assert!(win.scan_with_ir() && ir.is_active() && ir.is_sensitive(), "{kind:?}");
        assert_eq!(mode.is_sensitive(), detects, "{kind:?}");
        assert_eq!(note.property::<bool>("visible"), !detects, "{kind:?}");
    }
    {
        let (index, kind) = (1, ImageType::BwNegative);
        film.set_selected(index);
        assert_eq!(win.effective_params(1).image_type, kind);
        assert_eq!(toast(), scan_settings::infrared_warning());
        assert!(!win.scan_with_ir() && !ir.is_active() && !ir.is_sensitive());
        assert!(!method.is_sensitive() && !mode.is_sensitive());
        assert!(note.property::<bool>("visible"));
        assert_eq!(note.subtitle().as_deref(), Some(scan_settings::infrared_warning()));
        ir.set_active(true);
        assert_eq!(toast(), scan_settings::infrared_blocked());
        assert!(!ir.is_active() && !win.scan_with_ir());
        win.start_final_scan_of(1, None);
        assert!(!win.scan_with_ir());
        assert_eq!(toast(), tr("Scanning without infrared. Black and white film blocks infrared."));
        win.handle_scan_event(ScanEvent::Cancelled);
    }
    // Blocking IR does not edit the preference or silently run another filter.
    assert_eq!(win.effective_params(1).dust.method, DustMethod::Infrared);
    film.set_selected(0);
    assert!(ir.is_active() && win.scan_with_ir() && mode.is_sensitive());
    win.do_undo();
    assert!(!ir.is_active() && !mode.is_sensitive());
    note.activatable_widget().and_downcast::<gtk::Button>().unwrap().emit_clicked();
    assert_eq!(win.effective_params(1).dust.method, DustMethod::Software);
    assert!(mode.is_sensitive() && !method.is_sensitive());
    method.set_selected(0);
    assert_eq!(method.selected(), 1);
    assert_eq!(win.effective_params(1).dust.method, DustMethod::Software);

    // The preview being scanned may belong to a different film type.
    imp.roll.borrow_mut().as_mut().unwrap().add_frame();
    win.start_final_scan_of(2, None);
    assert!(win.scan_with_ir() && !ir.is_active());
    win.handle_scan_event(ScanEvent::Cancelled);
    film.set_selected(0);
    imp.roll.borrow_mut().as_mut().unwrap().frame_mut(2).unwrap().overrides.image_type = Some(ImageType::BwNegative);
    win.set_selection(vec![1, 2], Some(1));
    assert!(!ir.is_sensitive() && !method.is_sensitive());
    win.select_only(Some(1));
    assert!(ir.is_active() && method.is_sensitive());
    win.start_final_scan_of(2, None);
    assert!(!win.scan_with_ir() && ir.is_active());
    win.handle_scan_event(ScanEvent::Cancelled);

    // Choosing B&W before the next preview must apply to the empty frame,
    // even on a roll which already contains colour images.
    win.start_preview();
    feed_image(win, 120);
    win.handle_scan_event(ScanEvent::ScanDone);
    wait_for(|| !imp.busy.get());
    win.add_frame();
    let blank = win.selected().unwrap();
    film.set_selected(1);
    assert_eq!(win.effective_params(blank).image_type, ImageType::BwNegative);
    assert_eq!(win.effective_params(1).image_type, ImageType::ColourNegative);
    win.start_preview();
    assert_eq!(imp.scan_target.get(), Some(blank));
    assert!(!win.scan_with_ir() && !ir.is_sensitive());
    win.handle_scan_event(ScanEvent::Cancelled);
}

/// A synthetic Kodachrome slide: a dark ground and a white patch whose red and
/// blue shares are the ones given, written as 16-bit PNM so they survive intact.
fn write_slide(path: &std::path::Path, red: f32, blue: f32) {
    const SIDE: usize = 160;
    const WHITE: f32 = 0.93;
    let ground = [0.45f32, 0.30, 0.25];
    let mut bytes = format!("P6\n{SIDE} {SIDE}\n65535\n").into_bytes();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let px = if (40..80).contains(&x) && (40..80).contains(&y) { [WHITE.powf(red), WHITE, WHITE.powf(blue)] } else { ground };
            for v in px {
                bytes.extend_from_slice(&((v * 65535.0).round() as u16).to_be_bytes());
            }
        }
    }
    std::fs::write(path, bytes).unwrap();
}

/// Every widget under `root` that matches, in tree order.
fn all_of<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, predicate: &impl Fn(&T) -> bool, out: &mut Vec<T>) {
    let widget = root.upcast_ref::<gtk::Widget>();
    if let Some(w) = widget.clone().downcast::<T>().ok().filter(predicate) {
        out.push(w);
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        all_of(&c, predicate, out);
        child = c.next_sibling();
    }
}

/// `Red x, blue y` as the summary shows it, or the measured shares of a slide row.
/// Text without shares gives NaN, which no tolerance accepts.
fn shares_in(text: &str) -> (f32, f32) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let share = |i: usize| words.get(i).and_then(|w| w.trim_end_matches(',').parse::<f32>().ok()).unwrap_or(f32::NAN);
    (share(1), share(3))
}

/// The pixels of a frame's corrected sidebar picture.
fn corrected_bytes(win: &Window, idx: u32) -> Vec<u8> {
    let picture = win.imp().thumb_widgets.borrow()[&idx].corrected.0.clone();
    let texture = picture.paintable().and_downcast::<gtk::gdk::Texture>().expect("a corrected picture");
    texture_bytes(&texture)
}

/// Measure Film Colour…: five measurable slides with known shares and one with a
/// scanner profile. Checks the measurement, the dialog, Apply, undo and redo in
/// both selection cases, paste, and that the value survives a reopen.
fn check_measure(win: &Window) {
    use nv_process::{ImageType, InputProfile};
    let imp = win.imp();
    let parent = imp.roll_root.borrow().clone().unwrap().parent().unwrap().to_path_buf();
    let work = std::env::temp_dir().join(format!("nv-measure-{}", glib::uuid_string_random()));
    std::fs::create_dir_all(&work).unwrap();
    let shares = [(0.84f32, 0.70f32), (0.86, 0.71), (0.88, 0.72), (0.90, 0.73), (0.92, 0.74)];
    let mut files: Vec<std::path::PathBuf> = shares
        .iter()
        .enumerate()
        .map(|(k, &(red, blue))| {
            let path = work.join(format!("slide-{k}.pnm"));
            write_slide(&path, red, blue);
            path
        })
        .collect();
    let profiled = work.join("slide-profiled.pnm");
    write_slide(&profiled, 0.88, 0.72);
    files.push(profiled);

    assert!(win.create_named_roll(&parent, "Diapositives", false));
    let roll_root = imp.roll_root.borrow().clone().unwrap();
    // Kodachrome before the import, so the pictures rendered then are the ones compared later.
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.image_type = Some(ImageType::Kodachrome);
    win.import_raw_files(files);
    wait_for(|| !imp.busy.get() && win.has_image() && imp.thumbs.borrow().len() == 6);
    let mut profile = InputProfile::none();
    profile.name = "Test scanner".into();
    {
        let mut roll = imp.roll.borrow_mut();
        let roll = roll.as_mut().unwrap();
        // Frame 2 has shares of its own: Apply clears them, and undo brings them back.
        roll.frame_mut(2).unwrap().overrides.film_density = Some([0.9, 1.0, 0.7]);
        roll.frame_mut(6).unwrap().overrides.input = Some(profile);
    }
    gio::prelude::ActionGroupExt::activate_action(win, "select-all-frames", None);
    assert_eq!(win.selected_indices().len(), 6);
    wait_for(|| win.has_image());
    let before = corrected_bytes(win, 1);

    let dialog = show_dialog(win, "measure-film-colour");
    let apply = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap();
    let builtin = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Use Built-in Values"))).unwrap();
    assert!(builtin.is_visible(), "a frame has its own shares");
    wait_for(|| apply.is_sensitive());
    let summary = || {
        find::<gtk::Label>(&dialog, &|l: &gtk::Label| (l.label().starts_with("Red ") && l.label().contains("(now")) || l.label() == tr("At least three slides are needed."))
            .unwrap_or_else(|| {
                let mut all = Vec::new();
                all_of(&dialog, &|_: &gtk::Label| true, &mut all);
                panic!("no summary among {:?}", all.iter().map(|l| l.label().to_string()).collect::<Vec<_>>())
            })
            .label()
            .to_string()
    };
    let uncertain = || find::<gtk::Label>(&dialog, &|l: &gtk::Label| l.label().starts_with("Uncertain")).is_some_and(|l| l.is_visible());
    let checks = {
        let mut v = Vec::new();
        all_of(&dialog, &|c: &gtk::CheckButton| c.tooltip_text().as_deref() == Some(tr("Use this slide")), &mut v);
        v
    };
    assert_eq!(checks.len(), 6);
    assert_eq!(checks.iter().filter(|c| c.is_active()).count(), 5);
    assert!(!checks[5].is_sensitive() && !checks[5].is_active(), "the scanner profile slide is listed, not measured");
    assert!(find::<gtk::Label>(&dialog, &|l: &gtk::Label| l.label() == tr("A scanner profile is in use")).is_some_and(|l| l.is_visible()));
    let own: Vec<(f32, f32)> = {
        let mut v = Vec::new();
        all_of(&dialog, &|l: &gtk::Label| l.label().starts_with("Red ") && !l.label().contains("(now"), &mut v);
        v.iter().map(|l| shares_in(&l.label())).collect()
    };
    for (k, &(red, blue)) in shares.iter().enumerate() {
        assert!((own[k].0 - red).abs() < 0.02 && (own[k].1 - blue).abs() < 0.02, "slide {k}: {:?}", own[k]);
    }
    let (red, blue) = shares_in(&summary());
    assert!((red - 0.88).abs() < 0.02 && (blue - 0.72).abs() < 0.02, "group {red} {blue}");
    assert!(!uncertain(), "five slides are sure");
    snapshot(&dialog, "measure");

    // Unchecking changes the group; fewer than five checked is uncertain.
    // Tolerances are half a step (0.005): the steps are 0.01 apart.
    checks[4].set_active(false);
    wait_for(|| (shares_in(&summary()).0 - 0.87).abs() < 0.005);
    assert!(uncertain() && apply.is_sensitive());
    checks[3].set_active(false);
    wait_for(|| (shares_in(&summary()).0 - 0.86).abs() < 0.005);
    assert!(apply.is_sensitive());
    // Two checked slides are not enough.
    checks[2].set_active(false);
    wait_for(|| !apply.is_sensitive());
    assert_eq!(summary(), tr("At least three slides are needed."));
    for c in &checks[2..5] {
        c.set_active(true);
    }
    wait_for(|| (shares_in(&summary()).0 - 0.88).abs() < 0.005);
    assert!(apply.is_sensitive() && !uncertain());

    // Apply stores the shares on the roll and clears the selected frames' own.
    apply.emit_clicked();
    wait_for(|| !dialog.is_visible());
    let stored = {
        let roll = imp.roll.borrow();
        let roll = roll.as_ref().unwrap();
        for i in 1..=6 {
            assert_eq!(roll.frame(i).unwrap().overrides.film_density, None, "frame {i} keeps its own shares");
        }
        roll.settings.process.film_density.expect("stored on the roll")
    };
    assert!((stored[0] - 0.88).abs() < 0.02 && (stored[2] - 0.72).abs() < 0.02 && stored[1] == 1.0, "{stored:?}");
    let toast = || imp.notification.borrow().as_ref().unwrap().title().unwrap();
    assert_eq!(toast().as_str(), tr_format!("Film colour measured on {n} slides and applied to the roll", n = 5));
    wait_for(|| corrected_bytes(win, 1) != before);
    let applied = corrected_bytes(win, 1);

    let roll_density = || imp.roll.borrow().as_ref().unwrap().settings.process.film_density;
    let frame_density = |i: u32| imp.roll.borrow().as_ref().unwrap().frame(i).unwrap().overrides.film_density;

    // Several frames still selected: one undo restores the roll and the frames.
    win.do_undo();
    assert_eq!(roll_density(), None);
    assert_eq!(frame_density(2), Some([0.9, 1.0, 0.7]));
    wait_for(|| corrected_bytes(win, 1) == before);
    win.do_redo();
    assert_eq!(roll_density(), Some(stored));
    assert_eq!(frame_density(2), None);
    wait_for(|| corrected_bytes(win, 1) == applied);

    // One frame selected since: undo and redo still work.
    win.select_frame(3);
    wait_for(|| win.has_image());
    win.do_undo();
    assert_eq!(roll_density(), None);
    assert_eq!(frame_density(2), Some([0.9, 1.0, 0.7]));
    win.do_redo();
    assert_eq!(roll_density(), Some(stored));
    assert_eq!(frame_density(2), None);

    // Paste does not carry the film's shares from one frame to another.
    imp.roll.borrow_mut().as_mut().unwrap().frame_mut(4).unwrap().overrides.film_density = Some([0.5, 1.0, 0.5]);
    win.select_frame(4);
    wait_for(|| win.has_image());
    gio::prelude::ActionGroupExt::activate_action(win, "copy-look", None);
    win.select_frame(5);
    wait_for(|| win.has_image());
    gio::prelude::ActionGroupExt::activate_action(win, "paste-look", None);
    assert_eq!(frame_density(5), None);
    assert_eq!(win.effective_params(5).conversion.film_density, Some(stored));

    // The value survives closing and reopening the roll.
    win.flush_autosave();
    win.open_roll_at(&roll_root);
    wait_for(|| win.has_image());
    assert_eq!(roll_density(), Some(stored));

    imp.roll.borrow_mut().as_mut().unwrap().frame_mut(4).unwrap().overrides.film_density = None;
    // Undoing edits made before Apply leaves the film's colour alone, for one
    // frame in either scope and for several.
    let mut wrong: Vec<String> = Vec::new();
    let exposure = |v: f32, scope| {
        let mut p = imp.proc_params.borrow().clone().unwrap();
        p.conversion.exposure = v;
        win.commit_params_in(p, scope);
    };
    let film = [0.8, 1.0, 0.6];
    for (label, scope, several) in [("frame", imp::Scope::Frame, false), ("roll", imp::Scope::Roll, false), ("group", imp::Scope::Frame, true)] {
        win.apply_film_colour(&roll_root, Some(stored), 5);
        win.select_frame(3);
        wait_for(|| win.has_image());
        if several {
            imp.roll.borrow_mut().as_mut().unwrap().frame_mut(2).unwrap().overrides.film_density = Some([0.9, 1.0, 0.7]);
            gio::prelude::ActionGroupExt::activate_action(win, "select-all-frames", None);
        }
        exposure(0.3, scope);
        win.apply_film_colour(&roll_root, Some(film), 5);
        exposure(0.6, scope);
        win.do_undo();
        win.do_undo();
        let own: Vec<u32> = (1..=6).filter(|i| frame_density(*i).is_some()).collect();
        if roll_density() != Some(film) || !own.is_empty() {
            wrong.push(format!("{label}: undo changed the film colour: roll {:?}, frames {own:?}", roll_density()));
            for i in own {
                imp.roll.borrow_mut().as_mut().unwrap().frame_mut(i).unwrap().overrides.film_density = None;
            }
        }
        let shown = imp.proc_params.borrow().as_ref().unwrap().conversion.film_density;
        if shown != Some(film) {
            wrong.push(format!("{label}: the picture shows {shown:?}"));
        }
        if win.effective_params(3).conversion.exposure != 0.0 {
            wrong.push(format!("{label}: the exposure was not undone"));
        }
    }

    // Deleting a frame, or leaving the roll, ends the film colour's undo.
    win.select_frame(3);
    wait_for(|| win.has_image());
    win.apply_film_colour(&roll_root, Some(stored), 5);
    win.delete_frames(&[6]);
    win.do_undo();
    if roll_density() != Some(stored) {
        wrong.push("undo after deleting a frame took the film colour back".into());
    }
    win.apply_film_colour(&roll_root, Some(film), 5);
    assert!(win.create_named_roll(&parent, "Autre", false));
    win.open_roll_at(&roll_root);
    wait_for(|| win.has_image());
    win.do_undo();
    if roll_density() != Some(film) {
        wrong.push("undo after leaving the roll took the film colour back".into());
    }

    // The built-in values come back by the button.
    gio::prelude::ActionGroupExt::activate_action(win, "select-all-frames", None);
    let dialog = show_dialog(win, "measure-film-colour");
    let builtin = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Use Built-in Values"))).unwrap();
    assert!(builtin.is_visible());
    builtin.emit_clicked();
    wait_for(|| !dialog.is_visible());
    assert_eq!(roll_density(), None);
    assert!(wrong.is_empty(), "{wrong:#?}");

    std::fs::remove_dir_all(work).unwrap();
}

/// A slide of one film for Fit Colour Curve…: three neutral greys on a warm
/// ground, centred at these pixels of a 160 by 160 slide. Their green densities
/// are the middle column, and the shares follow the curve `0.6 g + 0.15 g²`
/// for blue and `0.885 g` for red.
const CURVE_GREYS: [(usize, usize, f32); 3] = [(36, 36, 0.5), (86, 36, 1.0), (36, 96, 1.5)];

fn write_curve_slide(path: &std::path::Path) {
    const SIDE: usize = 160;
    let ground = [0.45f32, 0.30, 0.25];
    let mut bytes = format!("P6\n{SIDE} {SIDE}\n65535\n").into_bytes();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let grey = CURVE_GREYS.iter().find(|(cx, cy, _)| x.abs_diff(*cx) < 6 && y.abs_diff(*cy) < 6);
            let px = match grey {
                Some(&(_, _, g)) => [10f32.powf(-0.885 * g), 10f32.powf(-g), 10f32.powf(-(0.6 * g + 0.15 * g * g))],
                None => ground,
            };
            for v in px {
                bytes.extend_from_slice(&((v * 65535.0).round() as u16).to_be_bytes());
            }
        }
    }
    std::fs::write(path, bytes).unwrap();
}

/// Fit Colour Curve…, through the window: the points are added by the click
/// handler on each slide, a ring removes its point, the result and Apply, undo
/// and redo, the points back after reopening, a preview without the curve and
/// its scan with it, Measure Film Colour taking the curve off, and Remove All Points.
fn check_film_curve(win: &Window) {
    use nv_process::film_colour::Advice;
    use nv_process::{ImageType, film_colour::FilmCurve};
    let imp = win.imp();
    let parent = imp.roll_root.borrow().clone().unwrap().parent().unwrap().to_path_buf();
    let work = std::env::temp_dir().join(format!("nv-curve-{}", glib::uuid_string_random()));
    std::fs::create_dir_all(&work).unwrap();
    let files: Vec<std::path::PathBuf> = (0..5)
        .map(|k| {
            let path = work.join(format!("curve-{k}.pnm"));
            write_curve_slide(&path);
            path
        })
        .collect();
    assert!(win.create_named_roll(&parent, "Corba", false));
    let roll_root = imp.roll_root.borrow().clone().unwrap();
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.image_type = Some(ImageType::Kodachrome);
    win.import_raw_files(files);
    wait_for(|| !imp.busy.get() && win.has_image() && imp.thumbs.borrow().len() == 5);

    let roll_curve = || imp.roll.borrow().as_ref().unwrap().settings.process.film_curve;
    let roll_density = || imp.roll.borrow().as_ref().unwrap().settings.process.film_density;
    assert_eq!(roll_curve(), None);
    let label_shown = |dialog: &gtk::Window, text: &str| find::<gtk::Label>(dialog, &|l: &gtk::Label| l.label() == text).is_some_and(|l| l.is_visible());

    let dialog = show_dialog(win, "film-curve");
    let ui = super::film_curve_ui::open_state(win).expect("the window's state");
    let bar = find::<gtk::ProgressBar>(&dialog, &|_: &gtk::ProgressBar| true).expect("the progress bar");
    wait_for(|| bar.fraction() > 0.0);
    assert!(bar.is_visible() && bar.text().is_some_and(|t| t.contains('5')), "{:?}", bar.text());
    wait_for(|| ui.shown_id().is_some());
    assert!(!bar.is_visible(), "the bar goes when every slide is measured");
    // These slides are measured too fast for a picture, so put the bar back for one.
    super::film_colour_ui::show_measuring(&bar, 2, 5);
    bar.set_visible(true);
    snapshot(&dialog, "film-curve-measuring");
    bar.set_visible(false);
    let list = find::<gtk::ListBox>(&dialog, &|_: &gtk::ListBox| true).expect("the slide list");
    let select = |i: usize| {
        if ui.current_slide() == Some(i) {
            return;
        }
        let before = ui.shown_id();
        list.select_row(list.row_at_index(i as i32).as_ref());
        wait_for(|| ui.current_slide() == Some(i) && ui.shown_id().is_some_and(|id| Some(id) != before));
    };
    // A click on a raw-scan point, through the handler a primary click calls.
    let click = |slide: usize, x: f64, y: f64| {
        select(slide);
        wait_for(|| ui.widget_of(x, y).is_some());
        let (sx, sy) = ui.widget_of(x, y).unwrap();
        super::film_curve_ui::press(&ui, sx, sy);
    };
    let centre = |cx: usize, cy: usize| ((cx as f64 + 0.5) / 160.0, (cy as f64 + 0.5) / 160.0);
    for slide in 0..5 {
        for (cx, cy, _) in CURVE_GREYS {
            let (x, y) = centre(cx, cy);
            click(slide, x, y);
        }
    }
    assert_eq!(ui.points_count(), 15);
    wait_for(|| ui.settled() && ui.fit_advice() == Some(Advice::Curve));
    assert!(label_shown(&dialog, tr("The curve fits better.")), "the result text");
    snapshot(&dialog, "film-curve");

    // A click on a ring removes its point; a click on the same place adds it again.
    select(4);
    let (x, y) = centre(86, 36);
    let (sx, sy) = ui.widget_of(x, y).unwrap();
    super::film_curve_ui::press(&ui, sx, sy);
    assert_eq!(ui.points_count(), 14, "the ring's point is removed");
    wait_for(|| ui.settled());
    super::film_curve_ui::press(&ui, sx, sy);
    assert_eq!(ui.points_count(), 15, "a click off a ring adds its point again");
    wait_for(|| ui.settled() && ui.fit_advice() == Some(Advice::Curve));

    // Until the next slide's picture is there, a click has nothing to measure.
    let before = ui.shown_id();
    list.select_row(list.row_at_index(0).as_ref());
    super::film_curve_ui::press(&ui, sx + 60.0, sy + 60.0);
    assert_eq!(ui.points_count(), 15, "a click measured the slide shown before");
    wait_for(|| ui.shown_id().is_some_and(|id| Some(id) != before));

    // The middle picture with the fit, and back.
    let toggle = find::<gtk::ToggleButton>(&dialog, &|t: &gtk::ToggleButton| t.label().as_deref() == Some(tr("Show Corrected With the Fit"))).unwrap();
    let proxy = ui.shown_id();
    toggle.set_active(true);
    assert!(!ui.rendered());
    wait_for(|| ui.rendered());
    toggle.set_active(false);
    wait_for(|| ui.rendered());
    assert_eq!(ui.shown_id(), proxy, "the scan is not read again to compare");

    // Automatic: its text, the toggle and Apply agree; adding a point puts the point fit back.
    let auto = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Automatic"))).unwrap();
    wait_for(|| auto.is_sensitive());
    let apply = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap();
    auto.emit_clicked();
    wait_for(|| ui.auto_verdict().is_some());
    let verdict = ui.auto_verdict().unwrap();
    let has_curve = matches!(verdict, nv_process::film_modes::ModeVerdict::Good | nv_process::film_modes::ModeVerdict::Unsure);
    assert!(label_shown(&dialog, &super::film_curve_ui::auto_text(verdict)), "the text for {verdict:?}");
    assert_eq!(toggle.is_active(), has_curve, "the toggle follows the curve for {verdict:?}");
    assert_eq!(apply.is_sensitive(), has_curve, "Apply follows the curve for {verdict:?}");
    snapshot(&dialog, "film-curve-auto");
    let (x, y) = centre(80, 120);
    click(0, x, y);
    assert_eq!(ui.auto_verdict(), None, "a point puts the point fit back");
    // The extra point changes the fit, so the text is the point fit's for whatever advice it now has.
    wait_for(|| ui.settled() && ui.fit_advice().is_some());
    let advice = super::film_curve_ui::advice_text(ui.fit_advice().unwrap());
    assert!(label_shown(&dialog, &advice), "the point fit's text is back");
    let (sx, sy) = ui.widget_of(x, y).unwrap();
    super::film_curve_ui::press(&ui, sx, sy);
    wait_for(|| ui.settled() && ui.points_count() == 15);
    wait_for(|| ui.fit_advice() == Some(Advice::Curve));

    let apply = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap();
    assert!(apply.is_sensitive());
    apply.emit_clicked();
    wait_for(|| !dialog.is_visible());
    let curve: FilmCurve = roll_curve().expect("the curve is on the roll");
    assert!((curve.blue[0] - 0.6).abs() < 0.03 && (curve.blue[1] - 0.15).abs() < 0.03, "{curve:?}");
    let density = roll_density().expect("the shares are on the roll");
    assert!((density[0] - 0.885).abs() < 0.02, "{density:?}");
    for i in 1..=5 {
        let roll = imp.roll.borrow();
        let frame = roll.as_ref().unwrap().frame(i).unwrap();
        assert!(frame.overrides.film_curve.is_none() && frame.overrides.film_density.is_none(), "frame {i} keeps its own");
    }

    // One undo takes the curve and the shares off; redo brings them back.
    win.do_undo();
    assert_eq!((roll_curve(), roll_density()), (None, None), "undo");
    win.do_redo();
    assert_eq!((roll_curve(), roll_density()), (Some(curve), Some(density)), "redo");

    // The points are saved with the roll's view, and back when it is opened again.
    win.flush_autosave();
    win.save_view_now();
    assert_eq!(session::load_roll(&roll_root).film_points.len(), 15, "saved with the view");
    win.open_roll_at(&roll_root);
    wait_for(|| win.has_image());
    assert_eq!(imp.film_points.borrow().len(), 15, "the points are back");
    assert_eq!(roll_curve(), Some(curve));
    let dialog = show_dialog(win, "film-curve");
    let ui = super::film_curve_ui::open_state(win).expect("the window's state");
    wait_for(|| ui.fit_advice() == Some(Advice::Curve));
    assert_eq!(ui.points_count(), 15, "the reopened window has the points");
    // Points, none of them Grey: the text says so, and a grey point makes the fit again.
    let remove_all = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Remove All Points"))).unwrap();
    remove_all.emit_clicked();
    wait_for(|| ui.points_count() == 0 && ui.settled());
    let kind = find::<gtk::DropDown>(&dialog, &|_: &gtk::DropDown| true).unwrap();
    kind.set_selected(2);
    let (x, y) = ((36.0 + 0.5) / 160.0, (36.0 + 0.5) / 160.0);
    wait_for(|| ui.widget_of(x, y).is_some());
    let (sx, sy) = ui.widget_of(x, y).unwrap();
    super::film_curve_ui::press(&ui, sx, sy);
    wait_for(|| ui.settled());
    assert!(label_shown(&dialog, tr("None of your points is marked Grey. Choose Grey, then click pavement or something white.")), "the none-grey text");
    assert!(
        find::<gtk::Label>(&dialog, &|l: &gtk::Label| l.label()
            == tr("Click pavement, concrete or something white. Use Same object only for a coloured thing that is in several slides."))
        .is_some(),
        "the hint under the selector"
    );
    dialog.close();
    wait_for(|| !dialog.is_visible());

    // A preview, made by a scan of the preview kind: it renders without the curve.
    win.start_preview();
    feed_image(win, 90);
    win.handle_scan_event(ScanEvent::ScanDone);
    wait_for(|| !imp.busy.get());
    // The canvas is read after its render has finished: the picture loads, then renders.
    let settle = || {
        let start = Instant::now();
        wait_for(|| start.elapsed() > Duration::from_millis(300));
        wait_for(|| !imp.render_busy.get());
    };
    win.select_frame(6);
    wait_for(|| win.has_image() && imp.preview_ready.get());
    settle();
    assert!(imp.proc_params.borrow().as_ref().unwrap().conversion.film_curve.is_some(), "the stored look keeps the curve");
    let preview_on = canvas_pixels(win).2;
    assert!(!preview_on.is_empty(), "the preview is on the canvas");
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.film_curve = None;
    win.load_params_for(Some(6));
    settle();
    let preview_off = canvas_pixels(win).2;
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.film_curve = Some(curve);
    win.load_params_for(Some(6));
    settle();
    assert_eq!(canvas_pixels(win).2, preview_off, "the preview renders without the curve");
    assert_eq!(preview_on, preview_off);
    // The scan of the first slide renders with it.
    win.select_frame(1);
    wait_for(|| win.has_image() && !imp.preview_ready.get());
    settle();
    let scan_on = canvas_pixels(win).2;
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.film_curve = None;
    win.load_params_for(Some(1));
    settle();
    assert_ne!(canvas_pixels(win).2, scan_on, "the scan renders with the curve");
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.film_curve = Some(curve);
    win.load_params_for(Some(1));
    settle();

    // Measure Film Colour takes the curve off, and one undo brings it back.
    gio::prelude::ActionGroupExt::activate_action(win, "select-all-frames", None);
    let dialog = show_dialog(win, "measure-film-colour");
    let measure_apply = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap();
    wait_for(|| measure_apply.is_sensitive());
    measure_apply.emit_clicked();
    wait_for(|| !dialog.is_visible());
    assert_eq!(roll_curve(), None, "Measure Film Colour takes the curve off");
    assert!(roll_density().is_some());
    win.do_undo();
    assert_eq!(roll_curve(), Some(curve), "undo brings the curve back");

    // Remove All Points leaves too few slides to fit.
    let dialog = show_dialog(win, "film-curve");
    let ui = super::film_curve_ui::open_state(win).expect("the window's state");
    wait_for(|| ui.fit_advice().is_some());
    let remove_all = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Remove All Points"))).unwrap();
    remove_all.emit_clicked();
    wait_for(|| ui.settled() && ui.points_count() == 0);
    wait_for(|| ui.fit_advice() == Some(Advice::NotEnough));
    assert!(label_shown(&dialog, tr("Click something grey in at least three slides, light and dark.")));
    let apply = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap();
    assert!(!apply.is_sensitive());
    dialog.close();
    wait_for(|| !dialog.is_visible());

    std::fs::remove_dir_all(work).unwrap();
}

#[path = "../../tests/support/immich.rs"]
mod mock_immich;

/// Exports go to the roll's own `exported` folder unless a folder was chosen, and the
/// folder follows the roll to its new place.
fn check_default_export_folder(win: &Window) {
    let imp = win.imp();
    let root = imp.roll_root.borrow().clone().unwrap();
    let default = root.join(nv_export::settings::ROLL_EXPORT_FOLDER);
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.folder = None;
    assert_eq!(win.export_folder(&win.export_settings()), default);
    let first = imp.export_jobs.borrow().len();
    win.queue_export(&[1]);
    wait_for(|| !win.exports_active());
    let super::export::JobState::Done(photo) = imp.export_jobs.borrow()[first].state.clone() else { panic!("not written") };
    assert!(photo.starts_with(&default) && photo.is_file(), "{}", photo.display());

    let files = || std::fs::read_dir(&default).unwrap().count();
    let again = |replace: bool| {
        imp.roll.borrow_mut().as_mut().unwrap().settings.export.replace_previous = replace;
        let n = imp.export_jobs.borrow().len();
        win.queue_export(&[1]);
        wait_for(|| !win.exports_active());
        let super::export::JobState::Done(p) = imp.export_jobs.borrow()[n].state.clone() else { panic!("not written") };
        p
    };
    let before = files();
    assert_ne!(again(false), photo, "off: the earlier file stays");
    assert_eq!(files(), before + 1);
    std::fs::write(&photo, b"old").unwrap();
    assert_eq!(again(true), photo, "on: the earlier file is replaced");
    assert_eq!(files(), before + 1);
    assert!(std::fs::metadata(&photo).unwrap().len() > 100, "by the new picture");
    let dialog = show_dialog(win, "export");
    let switch = find(&dialog, &|r: &adw::SwitchRow| r.title() == tr("Replace Previous Exports")).unwrap();
    assert!(switch.is_active(), "the roll remembers the choice");
    dialog.close();
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.replace_previous = false;

    check_renamed_folder(win, &root, &photo);

    let chosen = root.join("chosen");
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.folder = Some(chosen.clone());
    assert_eq!(win.export_folder(&win.export_settings()), chosen, "a chosen folder wins");
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.folder = None;

    let parent = root.parent().unwrap().to_path_buf();
    assert!(win.create_named_roll(&parent, "Pasta", false));
    let moved = imp.roll_root.borrow().clone().unwrap();
    assert_eq!(win.export_folder(&win.export_settings()), moved.join(nv_export::settings::ROLL_EXPORT_FOLDER), "the next roll's own folder");
    assert_ne!(moved, root);
}

/// Somebody renames the roll's folder in a file manager while it is open here.
fn check_renamed_folder(win: &Window, root: &std::path::Path, photo: &std::path::Path) {
    let imp = win.imp();
    let new = root.with_file_name("Renamed in Files.nvroll");
    let export = |win: &Window| {
        let n = imp.export_jobs.borrow().len();
        win.queue_export(&[1]);
        wait_for(|| !win.exports_active());
        let super::export::JobState::Done(p) = imp.export_jobs.borrow()[n].state.clone() else { panic!("not written") };
        p
    };
    let inside = photo.strip_prefix(root).unwrap();
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.replace_previous = true;

    // Saving goes to the folder, not to its old name.
    std::fs::rename(root, &new).unwrap();
    win.save_roll().expect("saved");
    assert_eq!(imp.roll_root.borrow().as_deref(), Some(new.as_path()));
    assert!(win.is_open_roll(Some(root)), "a window opened before the rename goes on");
    assert!(win.frame_source(1).unwrap().path.starts_with(&new) && win.frame_source(1).unwrap().path.is_file());
    assert_eq!(export(win), new.join(inside), "the earlier export is known under the new name");

    // Exporting straight after a rename, with no save between.
    std::fs::rename(&new, root).unwrap();
    assert_eq!(export(win), photo);
    assert!(!new.exists(), "the old folder is not made again");

    // And a rename while the job is under way.
    let n = imp.export_jobs.borrow().len();
    win.queue_export(&[1]);
    std::fs::rename(root, &new).unwrap();
    wait_for(|| !win.exports_active());
    let super::export::JobState::Done(p) = imp.export_jobs.borrow()[n].state.clone() else { panic!("not written: {:?}", imp.export_jobs.borrow()[n].state) };
    assert_eq!(p, new.join(inside));
    assert!(!root.exists(), "the old folder is not made again");

    // A chosen folder inside the roll is kept by its place in it.
    imp.roll.borrow_mut().as_mut().unwrap().settings.export.folder = Some(new.join("chosen"));
    win.save_roll().unwrap();
    let saved = RollStore::open(&new).unwrap().roll;
    assert_eq!(saved.settings.export.folder, Some("chosen".into()));
    assert_eq!(win.export_folder(&win.export_settings()), new.join("chosen"));

    // At the next start the last roll is found by its id.
    assert_eq!(super::session_ui::last_roll_now(root, Some(&saved.id)), Some(new.clone()));
    assert_eq!(super::session_ui::last_roll_now(root, None), None);

    std::fs::rename(&new, root).unwrap();
    let mut roll = imp.roll.borrow_mut();
    let export = &mut roll.as_mut().unwrap().settings.export;
    (export.folder, export.replace_previous) = (None, false);
}

/// A Kodachrome roll with no film named is "Kodachrome" in the files; a film the
/// person names wins; other image types are unchanged.
fn check_kodachrome_film(win: &Window) {
    use nv_process::ImageType;
    let imp = win.imp();
    let parent = imp.roll_root.borrow().clone().unwrap().parent().unwrap().to_path_buf();
    assert!(win.create_named_roll(&parent, "Diapositives", false));
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.image_type = Some(ImageType::Kodachrome);
    let settings = win.export_settings();
    let xmp = |win: &Window| {
        let (meta, info) = win.frame_metadata(1, &settings);
        (info.film_profile.clone(), String::from_utf8(nv_export::metadata::xmp_packet(&meta, &info)).unwrap())
    };
    let (film, packet) = xmp(win);
    assert_eq!(film, "Kodachrome");
    assert!(packet.contains("<nv:FilmStock>Kodachrome</nv:FilmStock>"), "{packet}");

    imp.roll.borrow_mut().as_mut().unwrap().film_stock = Some("Kodak Ektachrome E100".into());
    let (_, packet) = xmp(win);
    assert!(packet.contains("<nv:FilmStock>Kodak Ektachrome E100</nv:FilmStock>") && !packet.contains("<nv:FilmStock>Kodachrome"), "{packet}");

    imp.roll.borrow_mut().as_mut().unwrap().film_stock = None;
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.image_type = Some(ImageType::ColourNegative);
    assert_ne!(xmp(win).0, "Kodachrome", "only Kodachrome gets the name");
}

/// Restore Faded Colour follows the film and its measured black, gives way to a number set by
/// hand, comes back on undo, and leaves the rolls of before alone.
fn check_automatic_restore(win: &Window) {
    use nv_process::ImageType;
    let imp = win.imp();
    let parent = imp.roll_root.borrow().clone().unwrap().parent().unwrap().to_path_buf();
    assert!(win.create_named_roll(&parent, "Fading", false));
    assert_eq!(win.ensure_roll_and_frame(false), Some(1));
    let with = |f: &dyn Fn(&mut nv_store::Roll)| f(imp.roll.borrow_mut().as_mut().unwrap());
    let row = imp.colour_rows.borrow().as_ref().unwrap().1.clone();
    let says = || row.subtitle().unwrap().to_string();
    let acr = |i: u32| win.effective_params(i).colour.acr;
    let root = imp.roll_root.borrow().clone().unwrap();

    // By film type.
    for (t, amount) in [(ImageType::ColourNegative, 40.0), (ImageType::BwNegative, 0.0), (ImageType::Positive, 0.0), (ImageType::Kodachrome, 0.0)] {
        with(&|r| r.settings.process.image_type = Some(t));
        assert_eq!(acr(1), amount, "{t:?}");
    }

    // Five slides of a film that lost a fifth; the last one is measured from its file.
    let scan = |name: &str, scanner: &str, black| nv_store::RawRef {
        filename: name.into(),
        scan: nv_store::model::ScanSettings { scanner: scanner.into(), resolution_dpi: 3600, depth: 16, channels: 3, scanned_at: String::new() },
        has_ir: false,
        width_px: 96,
        height_px: 96,
        black,
    };
    with(&|r| {
        for i in 1..=5u32 {
            if r.frame(i).is_none() {
                r.frames.push(nv_store::Frame::new(i));
            }
            let f = r.frame_mut(i).unwrap();
            f.raw = Some(scan(&format!("s{i}.ppm"), "PLUSTEK OpticFilm 8200i", (i < 5).then_some(2.5)));
        }
    });
    win.load_params_for(Some(1));
    assert_eq!((acr(1), row.value()), (0.0, 0.0), "four slides are too few");
    let mut ppm = b"P6\n96 96\n65535\n".to_vec();
    let value = ((10f32.powf(-2.5) * 65535.0).round() as u16).to_be_bytes();
    (0..96 * 96 * 3).for_each(|_| ppm.extend(value));
    std::fs::create_dir_all(root.join("raw")).unwrap();
    std::fs::write(root.join("raw/s5.ppm"), ppm).unwrap();
    win.measure_fading();
    assert_eq!(says(), tr("Automatic: measuring the slides…"));
    wait_for(|| !imp.fading_busy.get());
    let black = imp.roll.borrow().as_ref().unwrap().frame(5).unwrap().raw.as_ref().unwrap().black;
    assert!(black.is_some_and(|b| (b - 2.5).abs() < 0.01), "{black:?}");
    assert_eq!((acr(1), row.value()), (40.0, 40.0));
    assert_eq!(says(), tr_format!("Automatic: about {p}% of the colour has faded", p = 20));

    // Edits count once there is a picture.
    let mut buf = nv_image::FrameBuf::new(96, Some(64), 8, 3);
    buf.append(&[150; 96 * 64 * 3]);
    win.load_frame_buf_for_test(buf);
    // By hand, for the frame and for the roll; undo is automatic again, not a stored 40.
    for scope in [history::Scope::Frame, history::Scope::Roll] {
        win.set_scope(scope);
        row.set_value(65.0);
        assert_eq!(acr(1), 65.0);
        assert_eq!(acr(2), if scope == history::Scope::Roll { 65.0 } else { 40.0 });
        assert!(!says().starts_with("Automatic"), "{}", says());
        win.do_undo();
        let roll = imp.roll.borrow();
        let roll = roll.as_ref().unwrap();
        assert_eq!((roll.settings.process.acr, roll.frame(1).unwrap().overrides.acr), (None, None), "{scope:?}");
    }
    assert_eq!((acr(1), acr(2)), (40.0, 40.0));

    // Another scanner's black is not comparable.
    with(&|r| r.frame_mut(5).unwrap().raw.as_mut().unwrap().scan.scanner = "Other".into());
    assert_eq!(acr(1), 0.0);
    with(&|r| r.frame_mut(5).unwrap().raw.as_mut().unwrap().scan.scanner = "PLUSTEK OpticFilm 8200i".into());

    // A roll from before keeps its 40, whatever its slides say, until Automatic is pressed.
    with(&|r| {
        r.settings.restore_auto = false;
        r.frames.iter_mut().for_each(|f| f.raw.as_mut().unwrap().black = Some(3.12));
    });
    win.load_params_for(Some(1));
    assert_eq!(acr(1), 40.0);
    win.restore_automatically();
    assert_eq!((acr(1), row.value()), (0.0, 0.0));
    assert_eq!(says(), tr_format!("Automatic: no fading found in {n} slides", n = 5));
}

/// Light balance is on for a new roll and off for one that does not record it; the switch sets
/// it for the roll or the frame, and undo takes it back.
fn check_light_balance(win: &Window) {
    let imp = win.imp();
    let row = imp.light_balance_row.borrow().clone().unwrap();
    let on = |i: u32| win.effective_params(i).detail.light_balance;
    win.load_params_for(Some(1));
    assert!(on(1) && on(2) && row.is_active(), "a new roll starts with it on");
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.light_balance = None;
    win.load_params_for(Some(1));
    assert!(!on(1) && !row.is_active(), "a roll from before keeps its look");
    for scope in [history::Scope::Frame, history::Scope::Roll] {
        win.set_scope(scope);
        row.set_active(true);
        assert_eq!((on(1), on(2)), (true, scope == history::Scope::Roll), "{scope:?}");
        win.do_undo();
        assert!(!on(1) && !on(2) && !row.is_active(), "{scope:?}");
    }
}

/// Preferences' File Name Default button puts back the built-in name and saves it.
fn check_name_default(win: &Window) {
    let imp = win.imp();
    let dialog = show_dialog(win, "preferences");
    set_field(&dialog, "File Name", "honeymoon-{frame}");
    assert_eq!(imp.prefs.borrow().export.template, "honeymoon-{frame}");
    let row = find::<adw::EntryRow>(&dialog, &|r: &adw::EntryRow| r.title() == tr("File Name")).unwrap();
    find::<gtk::Button>(&row, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Default"))).expect("a Default button").emit_clicked();
    let built_in = nv_export::ExportSettings::default().template;
    assert_eq!((row.text().as_str(), imp.prefs.borrow().export.template.as_str()), (built_in.as_str(), built_in.as_str()));
    dialog.close();
}

/// Automatic on slides whose commonest colours follow the curve: the verdict offers the curve,
/// the toggle and Apply are on, Apply writes the curve and the shares to the roll, and undo
/// takes them back.
fn check_automatic_curve(win: &Window) {
    use nv_process::film_modes::ModeVerdict;
    use nv_process::{ImageType, film_colour::FilmCurve};
    let imp = win.imp();
    let parent = imp.roll_root.borrow().clone().unwrap().parent().unwrap().to_path_buf();
    let work = std::env::temp_dir().join(format!("nv-auto-{}", glib::uuid_string_random()));
    std::fs::create_dir_all(&work).unwrap();
    let files: Vec<std::path::PathBuf> = (0..5)
        .map(|k| {
            let path = work.join(format!("auto-{k}.pnm"));
            write_auto_slide(&path);
            path
        })
        .collect();
    assert!(win.create_named_roll(&parent, "Automatica", false));
    imp.roll.borrow_mut().as_mut().unwrap().settings.process.image_type = Some(ImageType::Kodachrome);
    win.import_raw_files(files);
    wait_for(|| !imp.busy.get() && win.has_image() && imp.thumbs.borrow().len() == 5);
    let roll_curve = || imp.roll.borrow().as_ref().unwrap().settings.process.film_curve;
    let roll_density = || imp.roll.borrow().as_ref().unwrap().settings.process.film_density;
    assert_eq!(roll_curve(), None);

    let dialog = show_dialog(win, "film-curve");
    let ui = super::film_curve_ui::open_state(win).expect("the window's state");
    wait_for(|| ui.shown_id().is_some());
    let auto = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Automatic"))).unwrap();
    wait_for(|| auto.is_sensitive());
    let toggle = find::<gtk::ToggleButton>(&dialog, &|t: &gtk::ToggleButton| t.label().as_deref() == Some(tr("Show Corrected With the Fit"))).unwrap();
    auto.emit_clicked();
    wait_for(|| ui.auto_verdict().is_some());
    let verdict = ui.auto_verdict().unwrap();
    assert!(matches!(verdict, ModeVerdict::Unsure | ModeVerdict::Good), "the slides should offer the curve: {verdict:?}");
    assert!(toggle.is_active(), "the toggle is on");
    let apply = find::<gtk::Button>(&dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap();
    assert!(apply.is_sensitive(), "Apply is on");
    apply.emit_clicked();
    wait_for(|| !dialog.is_visible());
    let curve: FilmCurve = roll_curve().expect("the curve is on the roll");
    assert!((curve.blue[0] - 0.6).abs() < 0.03 && (curve.blue[1] - 0.15).abs() < 0.03, "{curve:?}");
    let density = roll_density().expect("the shares are on the roll");
    assert!((density[0] - 0.885).abs() < 0.02, "{density:?}");
    win.do_undo();
    assert_eq!((roll_curve(), roll_density()), (None, None), "undo takes the curve and the shares back");
    std::fs::remove_dir_all(work).unwrap();
}

/// Writes a slide whose ground and six patches all lie on the curve that Automatic should find.
fn write_auto_slide(path: &std::path::Path) {
    const SIDE: usize = 160;
    const PATCHES: [(usize, usize, f32); 6] = [(30, 30, 0.3), (90, 30, 0.6), (140, 30, 1.2), (30, 110, 1.5), (90, 110, 1.7), (140, 110, 0.45)];
    const GROUND: f32 = 0.9;
    let mut bytes = format!("P6\n{SIDE} {SIDE}\n65535\n").into_bytes();
    for y in 0..SIDE {
        for x in 0..SIDE {
            let g = PATCHES.iter().find(|(cx, cy, _)| x.abs_diff(*cx) < 10 && y.abs_diff(*cy) < 10).map_or(GROUND, |p| p.2);
            let px = [10f32.powf(-0.885 * g), 10f32.powf(-g), 10f32.powf(-(0.6 * g + 0.15 * g * g))];
            for v in px {
                bytes.extend_from_slice(&((v * 65535.0).round() as u16).to_be_bytes());
            }
        }
    }
    std::fs::write(path, bytes).unwrap();
}

fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, predicate: &impl Fn(&T) -> bool) -> Option<T> {
    let widget = root.upcast_ref::<gtk::Widget>();
    if let Some(result) = widget.clone().downcast::<T>().ok().filter(predicate) {
        return Some(result);
    }
    let mut child = widget.first_child();
    while let Some(w) = child {
        if let Some(result) = find(&w, predicate) {
            return Some(result);
        }
        child = w.next_sibling();
    }
    None
}

fn show_dialog(win: &Window, action: &str) -> gtk::Window {
    gio::prelude::ActionGroupExt::activate_action(win, action, None);
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .find(|w| w.transient_for().as_ref() == Some(win.upcast_ref()) && w.is_visible())
        .unwrap()
}

fn set_field(dialog: &gtk::Window, name: &str, text: &str) {
    find(dialog, &|r: &adw::EntryRow| r.title() == tr(name)).unwrap_or_else(|| panic!("missing field {name}")).set_text(text);
}

fn apply(dialog: &gtk::Window) {
    find(dialog, &|b: &gtk::Button| b.label().as_deref() == Some(tr("Apply"))).unwrap().emit_clicked();
}

fn check_metadata(win: &Window) {
    let dialog = show_dialog(win, "metadata");
    set_field(&dialog, "Description", "El primer carrete");
    set_field(&dialog, "Date Taken", "1987/02/29");
    apply(&dialog);
    assert!(dialog.is_visible());
    set_field(&dialog, "Date Taken", "1987/06");
    set_field(&dialog, "Place or address", "Pont de Pedra");
    set_field(&dialog, "Latitude, longitude", "https://www.openstreetmap.org/?mlat=41.98&mlon=2.82#map=12/41.9/2.5");
    let share = find(&dialog, &|r: &adw::SwitchRow| r.title() == tr("Include location in exports")).unwrap();
    assert!(!share.is_active());
    share.set_active(true);
    apply(&dialog);
    assert!(!dialog.is_visible());
    let dialog = show_dialog(win, "selection-metadata");
    assert_eq!(find(&dialog, &|r: &adw::ComboRow| r.title() == tr("Apply to")).unwrap().selected(), 1);
    set_field(&dialog, "Date Taken", "1990");
    set_field(&dialog, "Description", "La selecció");
    set_field(&dialog, "Latitude, longitude", "40,5; -2,25");
    set_field(&dialog, "Place or address", "Local");
    find(&dialog, &|r: &adw::SwitchRow| r.title() == tr("Include location in exports")).unwrap().set_active(false);
    apply(&dialog);
    assert!(!dialog.is_visible());
    let settings = win.export_settings();
    for i in [1, 2] {
        let (m, info) = win.frame_metadata(i, &settings);
        assert!(m.gps.is_empty() && m.place.is_empty());
        assert_eq!(m.caption, "La selecció");
        assert_eq!(m.date_taken, "1990");
        assert_eq!(info.scanner, "Plustek OpticFilm 8200i");
    }
    assert!(win.upload_description(1, &settings).contains("La selecció"));
    let disabled = nv_export::ExportSettings { embed_metadata: false, ..settings.clone() };
    assert!(win.upload_description(1, &disabled).is_empty());
    let general = win.frame_metadata(3, &settings).0;
    assert_eq!(general.place, "Pont de Pedra");
    assert_eq!(general.coordinates(), Some([41.98, 2.82]));
    assert_eq!(general.date_taken, "1987-06");
    assert_eq!(general.caption, "El primer carrete");
    let roll = win.imp().roll_root.borrow().clone().unwrap();
    let saved = RollStore::open(&roll).unwrap();
    assert_eq!(saved.roll.frame(2).unwrap().metadata.gps.as_deref(), Some("40.5, -2.25"));
}

fn check_mixed_locations(win: &Window) {
    // The first location is private. The third follows a public roll default.
    let saved = win.imp().roll.borrow().as_ref().unwrap().frames.clone();
    let focus = win.selected();
    win.set_selection(vec![1, 3], Some(1));
    win.sync_list_selection();
    let change = |mode: u32| {
        let d = show_dialog(win, "selection-metadata");
        let choices = find(&d, &|r: &adw::ComboRow| r.title() == tr("Location in exports")).unwrap();
        assert!(choices.is_visible());
        assert_eq!(choices.selected(), 0);
        choices.set_selected(mode);
        set_field(&d, "Photographer", "Test");
        apply(&d);
    };
    let exported = |i| win.frame_metadata(i, &win.export_settings()).0;
    change(0);
    assert!(exported(1).gps.is_empty());
    assert_eq!(exported(3).coordinates(), Some([41.98, 2.82]));
    change(1);
    assert!(exported(1).gps.is_empty() && exported(3).gps.is_empty());
    change(2);
    assert_eq!(exported(1).coordinates(), Some([40.5, -2.25]));
    assert_eq!(exported(3).coordinates(), Some([41.98, 2.82]));
    let d = show_dialog(win, "selection-metadata");
    find(&d, &|r: &adw::ActionRow| r.title() == tr("Clear location")).unwrap().emit_by_name::<()>("activated", &[]);
    apply(&d);
    for idx in [1, 3] {
        assert!(exported(idx).gps.is_empty());
        assert_eq!(exported(idx).creator, "Test");
        assert_eq!(win.imp().roll.borrow().as_ref().unwrap().frame(idx).unwrap().metadata.gps.as_deref(), Some(""));
    }
    assert_eq!(exported(1).date_taken, "1990");
    assert_eq!(exported(3).date_taken, "1987-06");
    win.imp().roll.borrow_mut().as_mut().unwrap().frames = saved;
    win.set_selection(vec![1, 2], focus);
    win.sync_list_selection();
    win.save_roll().unwrap();
}

fn check_immich_queue(win: &Window) {
    use crate::immich::State;
    use mock_immich::{ALBUM, ASSET, ME, server};
    let (url, requests) = server(vec![(200, r#"{"major":3}"#), (200, ME), (201, ASSET), (200, r#"[{"success":true,"id":"photo-1"}]"#), (503, "{}"), (200, "{}")]);
    let client = nv_immich::Client::connect(&url, nv_immich::SignIn::ApiKey("only-a-test-key".into())).unwrap();
    let imp = win.imp();
    imp.immich_client.replace(Some(client));
    imp.immich_album.replace(Some(serde_json::from_str(ALBUM).unwrap()));
    let destination = win.immich_destination(true, false).unwrap();
    win.queue_destinations(&[3], Some(destination), true);
    assert!(win.exports_active());
    let state = || imp.export_jobs.borrow().last().unwrap().immich.as_ref().unwrap().state.clone();
    wait_for(|| matches!(state(), State::Failed(_)));
    assert!(matches!(state(), State::Failed(nv_immich::Error::Http(503))));
    let list = imp.queue_list.borrow().clone().unwrap();
    find(&list, &|b: &gtk::Button| b.tooltip_text().as_deref() == Some(tr("Retry Immich upload"))).unwrap().emit_clicked();
    wait_for(|| !win.exports_active());
    assert!(matches!(state(), State::Done { duplicate: false }));
    let requests = requests.join().unwrap();
    assert!(requests[2].contains("El primer carrete") && requests[2].contains("1987-06"));
    assert!(requests[2].contains("Plustek OpticFilm 8200i"));
    assert!(!requests[2].contains("Pont de Pedra") && !requests[2].contains("GPSLatitude"));
    assert!(requests[3].starts_with("PUT /photos/api/albums/album-1/assets "));
    for request in &requests[4..] {
        assert!(request.starts_with("PUT /photos/api/assets/photo-1 "));
        assert!(!request.contains("latitude") && !request.contains("dateTimeOriginal"));
    }
    assert_eq!(win.frame_metadata(3, &win.export_settings()).0.coordinates(), Some([41.98, 2.82]));
    imp.immich_client.take();
    imp.immich_album.take();
}

fn rotate_from_context_menu(win: &Window) {
    let imp = win.imp();
    let split = imp.outer_split.borrow().clone().unwrap();
    let was_visible = split.shows_sidebar();
    split.set_show_sidebar(true);
    let list = imp.frame_list.borrow().clone().unwrap();
    let row = list.row_at_index(0).unwrap();
    // A mapped row can still have a stale allocation after the sidebar opens.
    // Wait until GTK hit-tests the actual point used by the secondary click.
    let center = || row.allocation().y() + row.height() / 2;
    wait_for(|| row.is_mapped() && row.height() > 0 && list.row_at_y(center()).as_ref() == Some(&row));
    let click = list
        .observe_controllers()
        .iter::<glib::Object>()
        .filter_map(Result::ok)
        .filter_map(|obj| obj.downcast::<gtk::GestureClick>().ok())
        .find(|c| c.button() == gtk::gdk::BUTTON_SECONDARY)
        .unwrap();
    let y = f64::from(center());
    click.emit_by_name::<()>("pressed", &[&1i32, &12.0f64, &y]);
    let popup = find(&split.sidebar().unwrap(), &|w: &gtk::PopoverMenu| w.is_visible()).unwrap();
    assert_eq!(win.selected_indices(), [1, 2]);
    assert!(popup.menu_model().is_some_and(|m| m.n_items() >= 3));
    // GTK closes the popover before asking its ancestor for the action.
    popup.popdown();
    popup.activate_action("win.rotate-right", None).unwrap();
    wait_for(|| popup.parent().is_none());
    split.set_show_sidebar(was_visible);
}

fn check_shared_raw(win: &Window) {
    win.select_frame(1);
    wait_for(|| win.has_image());
    let original = win.frame_source(1).unwrap().path;
    gio::prelude::ActionGroupExt::activate_action(win, "duplicate-frame", None);
    let copy = win.selected().unwrap();
    assert_ne!(copy, 1);
    assert_eq!(win.frame_source(copy).unwrap().path, original);
    let dialog = show_dialog(win, "delete-frame").downcast::<adw::MessageDialog>().unwrap();
    dialog.response("delete");
    assert!(win.frame_source(copy).is_none());
    assert!(original.is_file());
    assert_eq!(win.frame_source(1).unwrap().path, original);
}

fn check_scanner_picker(win: &Window) {
    use nv_device::{DeviceCapabilities, HolderKind, IrStyle};
    let plustek = DeviceCapabilities {
        device_name: "genesys:libusb:001:002".into(),
        vendor: "Plustek".into(),
        model: "OpticFilm 8200i".into(),
        has_film_source: true,
        film_source_value: Some("Transparency Adapter".into()),
        ir_source_value: Some("Transparency Adapter Infrared".into()),
        ir: IrStyle::SeparateScan,
        ir_registered: false,
        depths: vec![16],
        resolutions: vec![900, 1800, 3600, 7200],
        scan_area_mm: None,
        film_window_mm: Some([36.33, 25.]),
        has_preview_option: false,
        exposure_option: None,
        holder: HolderKind::ManualAdvance,
        streaming_progress: false,
        recommended_dpi: Some(3600),
        neutralise: vec![],
        buttons: vec![],
    };
    let other = DeviceCapabilities { device_name: "test:1".into(), vendor: "Test".into(), model: "Other".into(), ..plustek.clone() };
    win.imp().choose_requested.set(true);
    win.handle_scan_event(ScanEvent::DeviceList(vec![other, plustek]));
    assert_eq!(*win.imp().scanner_name.borrow(), "Plustek OpticFilm 8200i");
    let dialog = gtk::Window::list_toplevels().into_iter().filter_map(|w| w.downcast::<adw::MessageDialog>().ok()).find(|w| w.is_visible()).unwrap();
    assert_eq!(find(&dialog, &|_: &gtk::DropDown| true).unwrap().selected(), 1);
    find(&dialog, &|_: &gtk::CheckButton| true).unwrap().set_active(true);
    snapshot(&dialog, "scanner");
    dialog.response("use");
    assert_eq!(win.scan_dpi(), 3600);
    assert_eq!(win.preview_dpi(), 900);
    assert!(win.imp().manual_advance.get() && win.imp().device_ir.get());
}

/// The pixels of a sidebar picture, for comparing two of them.
fn texture_bytes(texture: &gtk::gdk::Texture) -> Vec<u8> {
    let (w, h) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0u8; w * h * 4];
    texture.download(&mut data, w * 4);
    data
}

/// The view of a roll comes back after a trip to another roll, and the other roll's folder
/// receives none of it. Also: a scanner answer that arrives while a picture loads keeps the canvas.
fn check_session(win: &Window) {
    let imp = win.imp();
    let home = imp.roll_root.borrow().clone().expect("a roll is open");
    let parent = home.parent().expect("a roll folder sits in a parent folder").to_owned();
    let key_home = |idx: u32| (Some(home.clone()), idx);
    let frame_two = win.frame_id(2).expect("frame 2 exists");

    // Frame 2 on its preview, with a suggestion closed, at 200 %, on the tone page.
    win.select_frame(2);
    wait_for(|| win.has_image());
    gio::prelude::ActionGroupExt::activate_action(win, "toggle-view", None);
    wait_for(|| win.has_image());
    assert!(imp.preview_view.borrow().contains(&2), "frame 2 shows its preview");
    imp.suggest_closed.borrow_mut().insert(key_home(2));
    win.set_scope(imp::Scope::Frame);
    win.set_zoom(Some(2.0));
    imp.curve_tabs.borrow()[2].set_active(true);
    imp.wheel_tabs.borrow()[2].set_active(true);
    imp.inspector_tabs.borrow()[1].set_active(true);
    assert_eq!(imp.zoom.get(), Some(2.0));

    // Another roll: the view of this one is saved, and the other one gets none of it.
    assert!(win.create_named_roll(&parent, "Sessió", false));
    let other = imp.roll_root.borrow().clone().expect("the new roll is open");
    let saved = session::load_roll(&home);
    assert_eq!(saved.selected, vec![frame_two.clone()]);
    assert_eq!(saved.focused.as_deref(), Some(frame_two.as_str()));
    assert_eq!(saved.preview_view, vec![frame_two.clone()]);
    assert_eq!(saved.suggest_closed, vec![frame_two.clone()]);
    assert_eq!((saved.scope.as_str(), saved.zoom, saved.page.as_str()), ("frame", Some(2.0), "tone"));
    assert_eq!((saved.curve_channel, saved.wheel_region), (2, 2));

    // Back home from disk: the picture is loaded again and everything is restored.
    win.open_roll_at(&home);
    wait_for(|| win.has_image());
    assert_eq!(win.selected_indices(), [2]);
    assert_eq!(win.selected(), Some(2));
    assert!(imp.preview_view.borrow().contains(&2));
    wait_for(|| imp.zoom.get() == Some(2.0));
    assert_eq!(imp.inspector_stack.borrow().as_ref().and_then(|s| s.visible_child_name()).as_deref(), Some("tone"));
    assert!(imp.inspector_tabs.borrow()[1].is_active());
    assert!(imp.curve_tabs.borrow()[2].is_active());
    assert!(imp.wheel_tabs.borrow()[2].is_active());
    assert_eq!((imp.curve_channel.get(), imp.wheel_region.get()), (2, 2));
    assert!(imp.suggest_closed.borrow().contains(&key_home(2)));
    assert!(imp.scope.get() == imp::Scope::Frame);
    assert_eq!(imp.roll.borrow().as_ref().unwrap().settings.process.look, Some(1));
    assert_eq!(RollStore::open(&other).unwrap().roll.settings.process.look, Some(1));
    let theirs = session::load_roll(&other);
    assert!(theirs.selected.is_empty() && theirs.focused.is_none() && theirs.preview_view.is_empty());
    assert!(theirs.suggest_closed.is_empty() && theirs.zoom.is_none());

    // Memory cleared, then reopened from disk: the closed suggestion comes back.
    win.open_roll_at(&other);
    imp.suggest_closed.borrow_mut().clear();
    win.open_roll_at(&home);
    assert!(imp.suggest_closed.borrow().contains(&key_home(2)));
    wait_for(|| win.has_image());

    // A scanner answer while the picture is still loading: the canvas stays.
    win.open_roll_at(&other);
    win.open_roll_at(&home);
    win.handle_scan_event(ScanEvent::DeviceList(Vec::new()));
    assert_eq!(imp.main_stack.borrow().as_ref().and_then(|s| s.visible_child_name()).as_deref(), Some("canvas"));
    wait_for(|| win.has_image());
    assert_eq!(imp.main_stack.borrow().as_ref().and_then(|s| s.visible_child_name()).as_deref(), Some("canvas"));
    imp.scan_state.replace(imp::ScanUiState::Ready { device_name: "test:0".into() });

    // Frame 1 has a preview and a scan: its two sidebar pictures exist and differ.
    wait_for(|| imp.thumbs.borrow().get(&1).is_some_and(|t| t.scanned.is_some() && t.corrected.is_some()));
    let thumb = imp.thumbs.borrow()[&1].clone();
    assert_ne!(texture_bytes(thumb.scanned.as_ref().unwrap()), texture_bytes(thumb.corrected.as_ref().unwrap()));
    snapshot(win, "thumbnails");
    check_session_edges(win, &home, &other);
}

/// Leaving a roll at awkward moments keeps its view too, and the last roll
/// comes back by itself.
fn check_session_edges(win: &Window, home: &std::path::Path, other: &std::path::Path) {
    let imp = win.imp();
    let page = || imp.main_stack.borrow().as_ref().and_then(|s| s.visible_child_name()).map(|n| n.to_string());
    let mut wrong: Vec<&str> = Vec::new();

    // The place in a picture larger than the window.
    win.set_zoom(Some(30.0));
    let scroll = imp.canvas_scroll.borrow().clone().unwrap();
    wait_for(|| scroll.hadjustment().upper() > scroll.hadjustment().page_size() * 1.5);
    let pause = |ms: u64| {
        let start = Instant::now();
        wait_for(|| start.elapsed() > Duration::from_millis(ms));
    };
    pause(200);
    let (h, v) = (scroll.hadjustment(), scroll.vadjustment());
    h.set_value(h.upper() * 0.1);
    v.set_value(v.upper() * 0.4);
    let place = win.view_centre().unwrap();
    win.open_roll_at(other);
    win.open_roll_at(home);
    // Left again before its picture has loaded.
    win.open_roll_at(other);
    if session::load_roll(home).zoom != Some(30.0) {
        wrong.push("the zoom was lost by leaving before the picture loaded");
        let mut again = session::load_roll(home);
        (again.zoom, again.centre) = (Some(30.0), Some(place));
        session::save_roll(home, &again).unwrap();
    }
    win.open_roll_at(home);
    wait_for(|| win.has_image() && imp.zoom.get() == Some(30.0));
    pause(300);
    let back = win.view_centre().unwrap();
    if place.iter().zip(back).any(|(a, b)| (a - b).abs() > 0.02) {
        eprintln!("place {place:?} came back as {back:?}");
        wrong.push("the place in the picture moved");
    }
    win.set_zoom(None);

    // Nothing selected: a closed suggestion is still remembered.
    win.select_only(None);
    win.sync_list_selection();
    win.open_roll_at(other);
    imp.suggest_closed.borrow_mut().clear();
    win.open_roll_at(home);
    if !imp.suggest_closed.borrow().contains(&(Some(home.to_owned()), 2)) {
        wrong.push("a closed suggestion was lost with nothing selected");
    }
    assert!(win.selected().is_some(), "a frame is shown when none was selected");
    wait_for(|| win.has_image());

    // A frame with no picture yet has nothing to protect from the scanner's page.
    win.add_frame();
    win.set_page("insert-film");
    win.handle_scan_event(ScanEvent::DeviceList(Vec::new()));
    if page().as_deref() != Some("no-scanner") {
        wrong.push("an empty frame hid the scanner's page");
    }
    imp.scan_state.replace(imp::ScanUiState::Ready { device_name: "test:0".into() });

    // What the application does at start.
    win.open_roll_at(other);
    win.open_roll_at(home);
    wait_for(|| session::load_window().last_roll.as_deref() == Some(home));
    imp.roll_root.replace(None);
    imp.roll.replace(None);
    win.reopen_last_roll();
    assert_eq!(imp.roll_root.borrow().as_deref(), Some(home), "the last roll did not open");
    let (w, h) = win.default_size();
    let saved = session::load_window();
    if (saved.width, saved.height) != (w, h) {
        eprintln!("window {w}x{h} saved as {}x{}", saved.width, saved.height);
        wrong.push("the window's own size was not what was saved");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The two sidebar pictures of a row: each opens its own picture on the canvas, the outline marks
/// the one on the canvas, and the view comes back after a trip to another roll. Every canvas picture
/// is compared with the proxy the canvas renders from. Puts the selection back as it was.
fn check_sides(win: &Window) {
    let imp = win.imp();
    let home = imp.roll_root.borrow().clone().expect("a roll is open");
    let before = (win.selected_indices(), win.selected());
    let frames: Vec<u32> = win.all_frame_indices();
    let both = frames.iter().copied().find(|&i| win.frame_files(i).is_some_and(|(p, s)| p.is_some() && s.is_some()));
    let scan_only = frames.iter().copied().find(|&i| win.frame_files(i).is_some_and(|(p, s)| p.is_none() && s.is_some()));
    assert!(both.is_some() || scan_only.is_some(), "the roll has a scanned frame");
    if let Some(idx) = both {
        check_side_pair(win, idx, &home);
    }
    if let Some(idx) = scan_only {
        check_side_scan_only(win, idx);
    }
    win.set_selection(before.0.clone(), before.1);
    win.sync_list_selection();
    if let Some(focus) = before.1 {
        win.load_selected_frame(focus);
    }
    if let Some(source) = before.1.and_then(|f| win.frame_source(f)) {
        settle_on(win, Some(source.path));
    }
}

/// Press the primary button on one of a row's pictures, as the person does, then wait for the canvas.
fn click_side(win: &Window, idx: u32, left: bool) {
    let imp = win.imp();
    let row = imp.thumb_widgets.borrow().get(&idx).cloned().expect("the row has its pictures");
    let slot = if left { &row.scanned_slot } else { &row.corrected_slot };
    let click = slot
        .observe_controllers()
        .iter::<glib::Object>()
        .filter_map(Result::ok)
        .filter_map(|obj| obj.downcast::<gtk::GestureClick>().ok())
        .find(|c| c.button() == gtk::gdk::BUTTON_PRIMARY)
        .expect("the picture has a primary click");
    click.emit_by_name::<()>("released", &[&1i32, &4.0f64, &4.0f64]);
    settle_on(win, win.frame_source(idx).map(|s| s.path));
}

/// Until the canvas shows `path` (any file when `None`) and has finished rendering it.
#[track_caller]
fn settle_on(win: &Window, path: Option<std::path::PathBuf>) {
    let imp = win.imp();
    let start = Instant::now();
    while !{
        let shown = imp.displayed_file.borrow().clone();
        let file_ok = match &path {
            Some(p) => shown.as_deref() == Some(p.as_path()),
            None => shown.is_some(),
        };
        file_ok && imp.proxy.borrow().is_some() && !imp.render_busy.get() && !imp.render_dirty.get()
    } {
        if start.elapsed() > Duration::from_secs(10) {
            panic!(
                "the canvas did not settle on {path:?}: shows {:?}, busy {}, dirty {}, selected {:?}, raw {:?}",
                imp.displayed_file.borrow(),
                imp.render_busy.get(),
                imp.render_dirty.get(),
                win.selected(),
                imp.raw_view.borrow()
            );
        }
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The canvas's pixels as last shown (before orientation and straightening).
fn canvas_pixels(win: &Window) -> (usize, usize, Vec<u8>) {
    win.imp().last_rgb.borrow().clone()
}

/// The proxy at its own size, as the as-scanned side shows it, without tone.
fn uncorrected(win: &Window) -> (usize, usize, Vec<u8>) {
    let proxy = win.imp().proxy.borrow().clone().expect("a proxy is loaded");
    let (w, h, rgba) = proxy.thumbnail_rgba(proxy.width.max(proxy.height) as u32);
    (w as usize, h as usize, rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect())
}

/// The proxy rendered through the frame's parameters: the corrected look.
fn corrected(win: &Window) -> (usize, usize, Vec<u8>) {
    let imp = win.imp();
    let proxy = imp.proxy.borrow().clone().expect("a proxy is loaded");
    let params = imp.proc_params.borrow().clone().expect("parameters are set");
    (proxy.width, proxy.height, nv_process::render(&proxy, &params))
}

/// Whether the (as-scanned, corrected) pictures of a row carry the outline.
fn outlined(win: &Window, idx: u32) -> (bool, bool) {
    let row = win.imp().thumb_widgets.borrow().get(&idx).cloned().expect("the row has its pictures");
    (row.scanned_slot.has_css_class("shown-picture"), row.corrected_slot.has_css_class("shown-picture"))
}

fn other_frame(win: &Window, idx: u32) -> u32 {
    win.all_frame_indices().into_iter().find(|&i| i != idx && win.frame_source(i).is_some()).expect("the roll has a second picture")
}

/// A frame with a preview and a scan: the two pictures are different files.
fn check_side_pair(win: &Window, idx: u32, home: &std::path::Path) {
    let imp = win.imp();
    let (preview, scan) = win.frame_files(idx).expect("the frame exists");
    let preview = preview.expect("a preview").path;
    let scan = scan.expect("a scan").path;
    let other = other_frame(win, idx);

    // From an unselected frame.
    win.select_frame(other);
    settle_on(win, win.frame_source(other).map(|s| s.path));
    assert!(!win.selected_indices().contains(&idx));
    click_side(win, idx, true);
    assert_eq!(win.selected_indices(), [idx], "the click selects the frame");
    assert!(imp.raw_view.borrow().contains(&idx), "the as-scanned side is on the canvas");
    assert_eq!(imp.displayed_file.borrow().as_deref(), Some(preview.as_path()), "left shows the preview file");
    let left = canvas_pixels(win);
    assert_eq!(left.2, uncorrected(win).2, "the left canvas picture is the uncorrected proxy");
    assert_eq!(outlined(win, idx), (true, false), "the outline marks the left picture");
    snapshot(win, "sides");

    click_side(win, idx, false);
    assert!(!imp.raw_view.borrow().contains(&idx), "the corrected side leaves the as-scanned view");
    assert_eq!(imp.displayed_file.borrow().as_deref(), Some(scan.as_path()), "right shows the scan file");
    assert_eq!(canvas_pixels(win).2, corrected(win).2, "the right canvas picture is the corrected look");
    assert_ne!(canvas_pixels(win).2, left.2, "the two sides differ on the canvas");
    assert_eq!(outlined(win, idx), (false, true), "the outline marks the right picture");

    // Several selected: a click replaces the selection with the frame clicked.
    win.set_selection(vec![other, idx], Some(other));
    win.sync_list_selection();
    win.load_selected_frame(other);
    settle_on(win, win.frame_source(other).map(|s| s.path));
    click_side(win, idx, true);
    assert_eq!(win.selected_indices(), [idx]);
    assert!(imp.raw_view.borrow().contains(&idx));

    // A click on the side already shown keeps the zoom.
    win.set_zoom(Some(2.0));
    wait_for(|| imp.zoom.get() == Some(2.0));
    let (zoom, centre) = (imp.zoom.get(), win.view_centre());
    click_side(win, idx, true);
    assert_eq!((imp.zoom.get(), win.view_centre()), (zoom, centre), "a repeated click resets nothing");
    win.set_zoom(None);

    // Rotation keeps the view: the picture is the same, rotated, and the outline stays.
    let r0 = win.orientation_of(idx).rotation;
    gio::prelude::ActionGroupExt::activate_action(win, "rotate-right", None);
    wait_for(|| win.orientation_of(idx).rotation != r0);
    assert!(imp.raw_view.borrow().contains(&idx), "rotation keeps the as-scanned view");
    assert_eq!(canvas_pixels(win).2, left.2);
    assert_eq!(outlined(win, idx), (true, false));
    for _ in 0..3 {
        gio::prelude::ActionGroupExt::activate_action(win, "rotate-right", None);
    }
    wait_for(|| win.orientation_of(idx).rotation == r0);

    // Dragging a level shows its effect before the button is released.
    win.begin_live_edit();
    win.update_live(|p| p.tone.midtone = 1.5);
    settle_on(win, Some(preview.clone()));
    assert_eq!(canvas_pixels(win).2, corrected(win).2, "a drag shows at once");
    win.update_live(|p| p.tone.midtone = 1.0);
    win.end_live_edit();
    click_side(win, idx, true);

    // An exposure edit in the as-scanned view returns to the corrected look.
    let mut edited = imp.proc_params.borrow().clone().expect("parameters are set");
    edited.conversion.exposure += 0.5;
    win.commit_params(edited);
    settle_on(win, Some(preview.clone()));
    assert!(!imp.raw_view.borrow().contains(&idx), "an edit leaves the as-scanned view");
    assert_eq!(canvas_pixels(win).2, corrected(win).2, "the edit shows at once");
    assert_ne!(canvas_pixels(win).2, left.2);
    // The canvas still holds the preview file, now corrected: that is the toggle-view picture.
    assert_eq!(outlined(win, idx), (false, false), "a corrected preview has no outline");
    win.do_undo();
    settle_on(win, Some(preview.clone()));
    assert_eq!(canvas_pixels(win).2, corrected(win).2);

    // Toggle-view outlines neither side; toggling back shows the scan on the right.
    click_side(win, idx, false);
    gio::prelude::ActionGroupExt::activate_action(win, "toggle-view", None);
    settle_on(win, Some(preview.clone()));
    assert_eq!(outlined(win, idx), (false, false), "toggle-view outlines neither side");
    gio::prelude::ActionGroupExt::activate_action(win, "toggle-view", None);
    settle_on(win, Some(scan.clone()));
    assert_eq!(outlined(win, idx), (false, true));

    // The keyboard does the same, for one selected frame only.
    win.set_selection(vec![other, idx], Some(idx));
    win.sync_list_selection();
    let action = win.lookup_action("toggle-as-scanned").and_downcast::<gio::SimpleAction>().expect("the action exists");
    assert!(!action.is_enabled(), "the action needs one frame");
    win.select_frame(idx);
    settle_on(win, Some(scan.clone()));
    assert!(action.is_enabled());
    gio::prelude::ActionGroupExt::activate_action(win, "toggle-as-scanned", None);
    settle_on(win, Some(preview.clone()));
    assert!(imp.raw_view.borrow().contains(&idx));
    assert_eq!(canvas_pixels(win).2, left.2);
    gio::prelude::ActionGroupExt::activate_action(win, "toggle-as-scanned", None);
    settle_on(win, Some(scan.clone()));
    assert!(!imp.raw_view.borrow().contains(&idx));

    // Another roll and back: the as-scanned side comes back; the other roll has none of it.
    click_side(win, idx, true);
    win.save_view_now();
    let id = win.frame_id(idx).expect("frame id");
    let parent = home.parent().expect("a roll folder sits in a parent folder").to_owned();
    assert!(win.create_named_roll(&parent, "Costats", false));
    let other_root = imp.roll_root.borrow().clone().expect("the new roll is open");
    assert!(imp.raw_view.borrow().is_empty(), "the new roll has no as-scanned frame");
    assert!(imp.thumb_widgets.borrow().is_empty(), "the new roll has no rows, so no outline");
    assert_eq!(session::load_roll(home).as_scanned, vec![id]);
    assert!(session::load_roll(&other_root).as_scanned.is_empty());
    win.open_roll_at(home);
    settle_on(win, Some(preview.clone()));
    assert!(imp.raw_view.borrow().contains(&idx), "the view comes back after another roll");
    assert_eq!(canvas_pixels(win).2, left.2);
    assert_eq!(outlined(win, idx), (true, false));
    click_side(win, idx, false);
}

/// A frame with only a scan: both pictures come from one file.
fn check_side_scan_only(win: &Window, idx: u32) {
    let imp = win.imp();
    let scan = win.frame_files(idx).and_then(|(_, s)| s).expect("a scan").path;
    let other = other_frame(win, idx);
    win.select_frame(other);
    settle_on(win, win.frame_source(other).map(|s| s.path));
    click_side(win, idx, true);
    assert_eq!(imp.displayed_file.borrow().as_deref(), Some(scan.as_path()));
    assert_eq!(canvas_pixels(win).2, uncorrected(win).2, "the scan's left picture is uncorrected");
    assert_eq!(outlined(win, idx), (true, false));
    let left = canvas_pixels(win);
    click_side(win, idx, false);
    assert_eq!(imp.displayed_file.borrow().as_deref(), Some(scan.as_path()));
    assert_eq!(canvas_pixels(win).2, corrected(win).2, "the scan's right picture is corrected");
    assert_ne!(canvas_pixels(win).2, left.2);
    assert_eq!(outlined(win, idx), (false, true));
}
