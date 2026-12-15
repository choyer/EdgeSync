//! Courses view: drag-and-drop or browse `.gpx`/`.tcx`/`.fit`/`.crs` route files into
//! `Garmin/NewFiles/` and inspect/manage installed courses in `Garmin/Courses/`.

use egui::{CornerRadius, Stroke};
use fastframe_ui::{
    AlertDialog, AlertDialogAction, Button, Empty, GroupBox, Icon, Label, Progress, Separator, Tag,
    TextRole, tokens,
};

use crate::app::EdgeSyncApp;
use crate::device::{CourseFile, CourseLocation, DeviceState, format_bytes};
use crate::fit;
use crate::icon::ui_icon;

/// Renders the Courses tab inside the main workspace panel.
pub fn show(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    match app.device_state.clone() {
        DeviceState::Disconnected => {
            Empty::new()
                .icon(ui_icon(Icon::Pin))
                .title("No Garmin Edge detected")
                .description(
                    "Connect your Garmin Edge via USB to send .gpx, .tcx, .fit, or .crs \
                     courses to Garmin/NewFiles/ or manage courses already on the device.",
                )
                .min_height(320.0)
                .show(ui, |ui| {
                    if ui
                        .add(Button::primary("Scan Again").icon(ui_icon(Icon::RefreshCw)))
                        .clicked()
                    {
                        app.poll_device_now();
                    }
                });
        }
        DeviceState::Unmounted {
            target,
            label,
            model,
        } => {
            Empty::new()
                .icon(ui_icon(Icon::Folder))
                .title(format!("{model} plugged in ({label})"))
                .description(format!(
                    "Mount {} ({}) first to send route files to Garmin/NewFiles/.",
                    target.as_str(),
                    target.helper_name(),
                ))
                .min_height(320.0)
                .show(ui, |ui| {
                    let busy = app.mount_in_progress;
                    if ui
                        .add(
                            Button::primary("Mount Device")
                                .icon(ui_icon(Icon::Folder))
                                .disabled(busy),
                        )
                        .clicked()
                    {
                        app.mount_detected_device(target.clone());
                    }
                    if busy {
                        ui.add_space(8.0);
                        ui.add(Progress::new().small());
                    }
                });
        }
        DeviceState::Connected(dev) => {
            show_connected_courses(app, ui, &dev);
        }
    }
}

fn show_connected_courses(
    app: &mut EdgeSyncApp,
    ui: &mut egui::Ui,
    dev: &crate::device::MountedDevice,
) {
    let theme = tokens(ui.ctx());
    let colors = &theme.colors;
    let muted = colors.muted_foreground;
    let is_busy = app.course_transfer_in_progress
        || app.course_picker_open
        || app.eject_in_progress
        || app.sync_progress.is_some();

    let queued: Vec<CourseFile> = app
        .courses
        .iter()
        .filter(|c| c.location == CourseLocation::QueuedNewFiles)
        .cloned()
        .collect();
    let installed: Vec<CourseFile> = app
        .courses
        .iter()
        .filter(|c| c.location == CourseLocation::InstalledCourse)
        .cloned()
        .collect();

    let mut trigger_pick = false;
    let mut trigger_open_new_files = false;
    let mut trigger_refresh = false;
    let mut trigger_remove_queued: Option<std::path::PathBuf> = None;
    let mut trigger_confirm_remove_installed: Option<CourseFile> = None;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Drop-zone & file chooser card
            let drop_fill = colors.group_box.background;
            let drop_border = colors.primary.background.gamma_multiply(0.45);
            egui::Frame::NONE
                .fill(drop_fill)
                .stroke(Stroke::new(1.5, drop_border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(Icon::Pin.size(22.0).color(colors.primary.background));
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.add(
                                Label::new("Send Routes & Courses to Garmin Edge")
                                    .font(TextRole::Title)
                                    .text_size(15.5),
                            );
                            ui.add(
                                Label::new(
                                    "Drag and drop .gpx, .tcx, .fit, or .crs files anywhere onto \
                                     this window, or choose files below. EdgeSync copies them to \
                                     Garmin/NewFiles/ so your Edge imports them automatically on \
                                     next restart.",
                                )
                                .font(TextRole::Caption)
                                .color(muted),
                            );
                        });
                    });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                Button::primary("Choose Course Files…")
                                    .icon(ui_icon(Icon::Plus))
                                    .loading(
                                        app.course_picker_open || app.course_transfer_in_progress,
                                    )
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_pick = true;
                        }
                        if ui
                            .add(
                                Button::new("Open NewFiles Folder")
                                    .icon(ui_icon(Icon::Folder))
                                    .small()
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_open_new_files = true;
                        }
                        if ui
                            .add(
                                Button::new("Refresh")
                                    .icon(ui_icon(Icon::RefreshCw))
                                    .small()
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_refresh = true;
                        }
                    });
                });

            ui.add_space(14.0);

            // 2. Queued in Garmin/NewFiles/
            GroupBox::new()
                .title(format!(
                    "Queued for Next Boot — Garmin/NewFiles/ ({})",
                    queued.len()
                ))
                .show(ui, |ui| {
                    if queued.is_empty() {
                        ui.add(
                            Label::new(
                                "No routes waiting in Garmin/NewFiles/. Drop a .gpx, .tcx, or \
                                 .fit course file to stage it for import.",
                            )
                            .font(TextRole::Caption)
                            .color(muted),
                        );
                    } else {
                        ui.add(
                            Label::new(
                                "Safely eject and power-cycle your Garmin Edge to convert and \
                                 import these files into Courses.",
                            )
                            .font(TextRole::Caption)
                            .color(muted),
                        );
                        ui.add_space(8.0);
                        for (idx, course) in queued.iter().enumerate() {
                            if idx > 0 {
                                ui.add(Separator::horizontal());
                                ui.add_space(4.0);
                            }
                            if show_course_row(ui, course, true, is_busy) {
                                trigger_remove_queued = Some(course.path.clone());
                            }
                            ui.add_space(4.0);
                        }
                    }
                });

            ui.add_space(14.0);

            // 3. Installed in Garmin/Courses/
            GroupBox::new()
                .title(format!(
                    "Installed on Device — Garmin/Courses/ ({})",
                    installed.len()
                ))
                .show(ui, |ui| {
                    if installed.is_empty() {
                        ui.add(
                            Label::new("No courses are currently stored in Garmin/Courses/.")
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                    } else {
                        for (idx, course) in installed.iter().enumerate() {
                            if idx > 0 {
                                ui.add(Separator::horizontal());
                                ui.add_space(4.0);
                            }
                            if show_course_row(ui, course, false, is_busy) {
                                trigger_confirm_remove_installed = Some(course.clone());
                            }
                            ui.add_space(4.0);
                        }
                    }
                });
        });

    if trigger_pick {
        app.pick_course_files();
    }
    if trigger_open_new_files {
        let _ = std::fs::create_dir_all(&dev.new_files_dir);
        app.open_folder(&dev.new_files_dir);
    }
    if trigger_refresh {
        app.poll_device_now();
    }
    if let Some(path) = trigger_remove_queued {
        app.delete_course_file(path);
    }
    if let Some(course) = trigger_confirm_remove_installed {
        app.pending_delete_course = Some(course);
    }
}

fn show_course_row(
    ui: &mut egui::Ui,
    course: &CourseFile,
    is_queued: bool,
    disabled: bool,
) -> bool {
    let muted = tokens(ui.ctx()).colors.muted_foreground;
    let mut remove_clicked = false;

    ui.horizontal(|ui| {
        let tag = if is_queued {
            Tag::warning(course.extension.as_str()).small()
        } else {
            Tag::info(course.extension.as_str()).small()
        };
        ui.add(tag);
        ui.add(Label::new(course.filename.as_str()));

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = if is_queued {
                "Remove queued file from Garmin/NewFiles/"
            } else {
                "Delete installed course from Garmin/Courses/…"
            };
            if ui
                .add(
                    Button::icon_only(ui_icon(Icon::Trash2))
                        .small()
                        .disabled(disabled)
                        .tooltip(tip),
                )
                .clicked()
            {
                remove_clicked = true;
            }
            ui.add_space(6.0);
            ui.add(
                Label::new(format_bytes(course.size_bytes))
                    .font(TextRole::Caption)
                    .color(muted),
            );
            if let Some(dt) = course.modified {
                ui.add_space(8.0);
                ui.add(
                    Label::new(fit::format_date(Some(dt)))
                        .font(TextRole::Caption)
                        .color(muted),
                );
            }
        });
    });

    remove_clicked
}

/// Confirmation dialog before removing an installed course from `Garmin/Courses/`.
pub fn show_delete_course_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    let Some(course) = app.pending_delete_course.clone() else {
        return;
    };
    let mut open = true;
    let resp = AlertDialog::new("delete-installed-course-confirm")
        .icon(ui_icon(Icon::Trash2))
        .title(format!("Remove \"{}\" from device?", course.filename))
        .description(
            "This deletes the course file from Garmin/Courses/ on your connected Garmin Edge.",
        )
        .confirm()
        .destructive()
        .ok_text("Remove Course")
        .cancel_text("Cancel")
        .centered()
        .show(ctx, &mut open);

    match resp.action {
        Some(AlertDialogAction::Ok) => {
            app.pending_delete_course = None;
            app.delete_course_file(course.path);
        }
        Some(AlertDialogAction::Cancel) => {
            app.pending_delete_course = None;
        }
        None if !open => {
            app.pending_delete_course = None;
        }
        None => {}
    }
}
