//! Garmin Connect sign-in and MFA dialogs with 1Password CLI autofill and
//! native/clipboard paste fallback.

use fastframe_ui::{
    Alert, Button, Dialog, Icon, Input, Label, Progress, Separator, TextRole, Tint,
};

use crate::app::{AuthState, EdgeSyncApp};
use crate::icon::ui_icon;

/// Renders the Garmin Connect login dialog and/or MFA verification dialog.
pub fn show_dialogs(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    if app.show_login_dialog {
        show_login_dialog(app, ctx);
    }
    if app.show_mfa_dialog {
        show_mfa_dialog(app, ctx);
    }
}

fn show_login_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    let mut open = app.show_login_dialog;
    let auth_busy = matches!(app.auth_state, AuthState::SigningIn | AuthState::Checking);
    let busy = auth_busy || app.op_busy;
    let mut trigger_login = false;
    let mut trigger_cancel = false;
    let mut trigger_op_detect = false;
    let mut selected_op_item: Option<(String, Option<String>)> = None;
    let mut paste_email = false;
    let mut paste_password = false;

    Dialog::new("garmin-login-dialog")
        .title("Sign in to Garmin Connect")
        .description(
            "Your password is used once to obtain Garmin session tokens and is never saved to disk.",
        )
        .width(460.0)
        .centered()
        .show(ctx, &mut open, |ui| {
            let muted = fastframe_ui::tokens(ui.ctx()).colors.muted_foreground;

            if let Some(err) = &app.login_error {
                Alert::new(err.as_str()).tint(Tint::Danger).show(ui);
                ui.add_space(10.0);
            }

            if let Some(status) = &app.op_status {
                Alert::info(status.as_str()).show(ui);
                ui.add_space(10.0);
            }

            // --- 1Password quick fill bar (only shown when `op` CLI is installed) ---
            if app.op_available {
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            Button::new("Fill from 1Password")
                                .icon(ui_icon(Icon::Lock))
                                .small()
                                .disabled(busy)
                                .tooltip(
                                    "Uses your local 1Password CLI (`op`) with desktop biometric/Polkit unlock to detect and fill Garmin Connect credentials.",
                                ),
                        )
                        .clicked()
                    {
                        trigger_op_detect = true;
                    }
                    if app.op_busy {
                        ui.add_space(6.0);
                        ui.add(Progress::new().small());
                        ui.add(Label::new("Waiting for 1Password…").font(TextRole::Caption).color(muted));
                    } else {
                        ui.add_space(6.0);
                        ui.add(
                            Label::new("Or type / Ctrl+V / Paste below")
                                .font(TextRole::Caption)
                                .color(muted),
                        );
                    }
                });

                // Multiple Garmin items picker
                if !app.op_candidates.is_empty() {
                    ui.add_space(8.0);
                    let candidates = app.op_candidates.clone();
                    for item in candidates {
                        ui.horizontal(|ui| {
                            let label = if item.vault_name.is_empty() {
                                item.title.clone()
                            } else {
                                format!("{}  ({})", item.title, item.vault_name)
                            };
                            if ui
                                .add(Button::new(label).small().disabled(busy))
                                .clicked()
                            {
                                selected_op_item = Some((item.id, Some(item.vault_id)));
                            }
                            if let Some(url) = &item.url_hint {
                                ui.add(
                                    Label::new(url.as_str())
                                        .font(TextRole::Caption)
                                        .color(muted),
                                );
                            }
                        });
                    }
                }

                // Manual 1Password item lookup fallback if auto-detect found 0 matches
                if app.op_show_manual_picker {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            Input::new(&mut app.op_manual_item)
                                .placeholder("1Password item name or ID")
                                .small()
                                .width(270.0)
                                .disabled(busy),
                        );
                        let can_fetch = !busy && !app.op_manual_item.trim().is_empty();
                        if (ui
                            .add(Button::new("Fetch Item").small().disabled(!can_fetch))
                            .clicked())
                            || (can_fetch
                                && resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            selected_op_item = Some((app.op_manual_item.clone(), None));
                        }
                    });
                }

                ui.add_space(10.0);
                ui.add(Separator::horizontal());
                ui.add_space(10.0);
            }

            // --- Manual / Clipboard fallback inputs ---
            ui.add(Label::new("Garmin Email").font(TextRole::Caption));
            ui.add_space(4.0);
            let email_resp = ui.horizontal(|ui| {
                let r = ui.add(
                    Input::new(&mut app.login_email)
                        .placeholder("you@example.com")
                        .width(340.0)
                        .disabled(busy),
                );
                if ui
                    .add(
                        Button::new("Paste")
                            .icon(ui_icon(Icon::Copy))
                            .small()
                            .disabled(busy)
                            .tooltip("Paste email from clipboard (or press Ctrl+V in the field)"),
                    )
                    .clicked()
                {
                    paste_email = true;
                }
                r
            }).inner;

            ui.add_space(10.0);
            ui.add(Label::new("Password").font(TextRole::Caption));
            ui.add_space(4.0);
            let pass_resp = ui.horizontal(|ui| {
                let r = ui.add(
                    Input::new(&mut app.login_password)
                        .placeholder("••••••••")
                        .password()
                        .mask_toggle()
                        .width(340.0)
                        .disabled(busy),
                );
                if ui
                    .add(
                        Button::new("Paste")
                            .icon(ui_icon(Icon::Copy))
                            .small()
                            .disabled(busy)
                            .tooltip("Paste password from clipboard (or press Ctrl+V in the field)"),
                    )
                    .clicked()
                {
                    paste_password = true;
                }
                r
            }).inner;

            if !busy
                && (email_resp.lost_focus() || pass_resp.lost_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
            {
                trigger_login = true;
            }

            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if auth_busy {
                    ui.add(Progress::new().small());
                    ui.add_space(6.0);
                    ui.add(Label::new("Signing in via Garmin SSO…").color(muted));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_submit = !busy
                        && !app.login_email.trim().is_empty()
                        && !app.login_password.is_empty();
                    if ui
                        .add(
                            Button::primary("Sign In")
                                .icon(ui_icon(Icon::Check))
                                .disabled(!can_submit),
                        )
                        .clicked()
                    {
                        trigger_login = true;
                    }
                    if ui.add(Button::new("Cancel").disabled(auth_busy)).clicked() {
                        trigger_cancel = true;
                    }
                });
            });
        });

    if paste_email {
        app.paste_into_email();
    }
    if paste_password {
        app.paste_into_password();
    }
    if trigger_op_detect {
        app.fill_from_1password();
    }
    if let Some((item_ref, vault_id)) = selected_op_item {
        app.fill_from_1password_item(item_ref, vault_id);
    }
    if trigger_cancel || !open {
        open = false;
        app.login_password.clear();
        app.login_error = None;
        app.op_status = None;
        app.op_candidates.clear();
    }
    if trigger_login {
        app.submit_login();
    }
    app.show_login_dialog = open;
}

fn show_mfa_dialog(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    let mut open = app.show_mfa_dialog;
    let mut submit = false;
    let mut cancel = false;
    let mut fill_otp = false;
    let mut paste_otp = false;
    let has_op_otp = app
        .op_active_item
        .as_ref()
        .is_some_and(|(_, _, has_otp)| *has_otp);

    Dialog::new("garmin-mfa-dialog")
        .title("Garmin Verification Code")
        .description(
            "Enter the 6-digit MFA code Garmin sent to your email, SMS, or authenticator app.",
        )
        .width(410.0)
        .centered()
        .show(ctx, &mut open, |ui| {
            if let Some(err) = &app.mfa_error {
                Alert::new(err.as_str()).tint(Tint::Danger).show(ui);
                ui.add_space(8.0);
            }

            if has_op_otp && app.op_available {
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            Button::new("Fill OTP from 1Password")
                                .icon(ui_icon(Icon::Lock))
                                .small()
                                .disabled(app.op_otp_busy),
                        )
                        .clicked()
                    {
                        fill_otp = true;
                    }
                    if app.op_otp_busy {
                        ui.add_space(6.0);
                        ui.add(Progress::new().small());
                    }
                });
                ui.add_space(10.0);
            }

            ui.add(Label::new("Verification Code").font(TextRole::Caption));
            ui.add_space(4.0);
            let resp = ui
                .horizontal(|ui| {
                    let r = ui.add(
                        Input::new(&mut app.mfa_code)
                            .placeholder("123456")
                            .width(290.0),
                    );
                    if ui
                        .add(Button::new("Paste").icon(ui_icon(Icon::Copy)).small())
                        .clicked()
                    {
                        paste_otp = true;
                    }
                    r
                })
                .inner;

            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }

            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_submit = !app.mfa_code.trim().is_empty();
                if ui
                    .add(
                        Button::primary("Verify")
                            .icon(ui_icon(Icon::Check))
                            .disabled(!can_submit),
                    )
                    .clicked()
                {
                    submit = true;
                }
                if ui.add(Button::new("Cancel")).clicked() {
                    cancel = true;
                }
            });
        });

    if fill_otp {
        app.fill_otp_from_1password();
    }
    if paste_otp {
        app.paste_into_mfa();
    }
    if submit {
        app.submit_mfa_code();
    } else if cancel || !open {
        app.cancel_mfa();
    }
}
