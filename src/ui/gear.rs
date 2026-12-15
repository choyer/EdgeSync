//! Gear view: top-level Garmin Connect (full CRUD) and Strava (read-only) equipment tables,
//! right-click context menus, default selection, and Add/Edit/Delete dialogs.

use fastframe_ui::{
    Alert, AlertDialog, AlertDialogAction, Button, Column, Dialog, Empty, Icon, Input, Label, Menu,
    MenuItem, Picker, PickerOption, Progress, ScrollbarMode, Table, TableCell, TableDelegate,
    TableHeaderConfiguration, TableRowConfiguration, TableStyle, Tag, TextRole, Textarea, Tint,
    Toggle, Toolbar, tokens,
};

use crate::app::{ActiveTab, AuthState, EdgeSyncApp, GearPlatform, StravaAuthState};
use crate::fit;
use crate::icon::ui_icon;
use crate::ledger::GearItem;

const GARMIN_GEAR_TYPES: &[(&str, &str)] = &[
    ("BIKE", "Bike"),
    ("SHOES", "Shoes"),
    ("OTHER", "Other"),
    ("SWIM", "Swim"),
    ("SNOW", "Snow"),
];

fn gear_type_matches(current: &str, wire: &str) -> bool {
    let norm = current.trim().to_ascii_uppercase();
    match wire {
        "BIKE" => matches!(norm.as_str(), "BIKE" | "BIKES" | "BICYCLE" | "CYCLING"),
        "SHOES" => matches!(norm.as_str(), "SHOES" | "SHOE" | "RUNNING_SHOES"),
        "SWIM" => matches!(norm.as_str(), "SWIM" | "SWIMMING"),
        "SNOW" => matches!(norm.as_str(), "SNOW" | "SKIS" | "SKI" | "SNOWBOARD"),
        other => norm == other,
    }
}

const GARMIN_BIKE_BRANDS: &[&str] = &[
    "Other",
    "3T",
    "All-City",
    "Argon 18",
    "Bianchi",
    "BMC",
    "Breezer",
    "Brompton",
    "Cannondale",
    "Canyon",
    "Cervélo",
    "Cinelli",
    "Colnago",
    "Commencal",
    "Cube",
    "De Rosa",
    "Devinci",
    "Diamondback",
    "Evil",
    "Factor",
    "Felt",
    "Focus",
    "Fuji",
    "Ghost",
    "Giant",
    "GT",
    "Haro",
    "Ibis",
    "Jamis",
    "Kestrel",
    "Kona",
    "Kuota",
    "Lapierre",
    "Litespeed",
    "Liv",
    "Look",
    "Marin",
    "Merida",
    "Moots",
    "Niner",
    "Norco",
    "Open",
    "Orbea",
    "Parlee",
    "Pinarello",
    "Pivot",
    "Polygon",
    "Quintana Roo",
    "Rad Power",
    "Raleigh",
    "Ridley",
    "Rocky Mountain",
    "Rondo",
    "Salsa",
    "Santa Cruz",
    "Schwinn",
    "Scott",
    "Seven",
    "Specialized",
    "State Bicycle",
    "Surly",
    "Tern",
    "Time",
    "Transition",
    "Trek",
    "Wilier",
    "Yeti",
    "YT",
];

const GARMIN_SHOE_BRANDS: &[&str] = &[
    "Other",
    "Adidas",
    "Altra",
    "ASICS",
    "Brooks",
    "Hoka",
    "Inov-8",
    "La Sportiva",
    "Merrell",
    "Mizuno",
    "New Balance",
    "Nike",
    "On",
    "Puma",
    "Reebok",
    "Salomon",
    "Saucony",
    "Skechers",
    "Topo Athletic",
    "Under Armour",
    "Vibram",
];

const GARMIN_OTHER_BRANDS: &[&str] = &["Other"];

fn garmin_brand_options(
    gear_type: &str,
    existing_gear: &[GearItem],
    current_brand: &str,
) -> Vec<String> {
    let base: &[&str] = if gear_type_matches(gear_type, "BIKE") {
        GARMIN_BIKE_BRANDS
    } else if gear_type_matches(gear_type, "SHOES") {
        GARMIN_SHOE_BRANDS
    } else {
        GARMIN_OTHER_BRANDS
    };
    let mut out: Vec<String> = base.iter().map(|&s| s.to_owned()).collect();
    let mut push_unique = |val: &str| {
        let trimmed = val.trim();
        if !trimmed.is_empty() && !out.iter().any(|b| b.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_owned());
        }
    };
    for item in existing_gear {
        push_unique(&item.brand);
    }
    push_unique(current_brand);
    out
}

fn brand_section_key(brand: &str) -> String {
    match brand.trim().chars().next() {
        Some(ch) if ch.is_ascii_alphabetic() => ch.to_ascii_uppercase().to_string(),
        Some(ch) if ch.is_alphabetic() => ch.to_uppercase().collect(),
        _ => "#".to_owned(),
    }
}

fn grouped_garmin_brands(
    gear_type: &str,
    existing_gear: &[GearItem],
    current_brand: &str,
) -> Vec<(String, Vec<String>)> {
    let mut all = garmin_brand_options(gear_type, existing_gear, current_brand);
    all.sort_by_key(|b| b.to_ascii_lowercase());

    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for brand in all {
        let key = brand_section_key(&brand);
        if let Some(last) = groups.last_mut()
            && last.0 == key
        {
            last.1.push(brand);
        } else {
            groups.push((key, vec![brand]));
        }
    }
    groups
}

const STRAVA_GEAR_SETTINGS_URL: &str = "https://www.strava.com/settings/gear";

/// Renders the Gear tab inside the main workspace panel.
pub fn show(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    let garmin_active_count = app.garmin_gear.iter().filter(|g| !g.is_retired()).count();
    let strava_count = app.strava_bikes.len();

    // Platform switcher: Garmin Connect | Strava
    ui.horizontal(|ui| {
        let garmin_label = if matches!(app.auth_state, AuthState::SignedIn { .. }) {
            format!("Garmin Connect ({garmin_active_count})")
        } else {
            "Garmin Connect".to_owned()
        };
        let garmin_btn = if app.gear_platform == GearPlatform::Garmin {
            Button::primary(garmin_label).icon(ui_icon(Icon::User))
        } else {
            Button::new(garmin_label).icon(ui_icon(Icon::User))
        };
        if ui.add(garmin_btn.small()).clicked() {
            app.gear_platform = GearPlatform::Garmin;
            app.gear_context_id = None;
        }

        let strava_label = if matches!(app.strava_state, StravaAuthState::Connected { .. }) {
            format!("Strava ({strava_count})")
        } else {
            "Strava".to_owned()
        };
        let strava_btn = if app.gear_platform == GearPlatform::Strava {
            Button::primary(strava_label).icon(ui_icon(Icon::Globe))
        } else {
            Button::new(strava_label).icon(ui_icon(Icon::Globe))
        };
        if ui.add(strava_btn.small()).clicked() {
            app.gear_platform = GearPlatform::Strava;
            app.gear_context_id = None;
        }
    });

    ui.add_space(12.0);

    match app.gear_platform {
        GearPlatform::Garmin => show_garmin_gear(app, ui),
        GearPlatform::Strava => show_strava_gear(app, ui),
    }
}

fn show_garmin_gear(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    if !matches!(app.auth_state, AuthState::SignedIn { .. }) {
        Empty::new()
            .icon(ui_icon(Icon::Lock))
            .title("Sign in to Garmin Connect")
            .description(
                "Sign in to view, add, edit, retire, or delete your Garmin Connect gear and set \
                 a default bike/unicycle for EdgeSync uploads.",
            )
            .min_height(300.0)
            .show(ui, |ui| {
                if ui
                    .add(Button::primary("Sign In").icon(ui_icon(Icon::Lock)))
                    .clicked()
                {
                    app.open_login_dialog();
                }
            });
        return;
    }

    let is_busy = app.garmin_gear_loading || app.garmin_gear_mutating;
    if is_busy {
        ui.horizontal(|ui| {
            ui.add(Progress::new().small());
            ui.add_space(6.0);
            let msg = if app.garmin_gear_mutating {
                "Saving gear changes to Garmin Connect…"
            } else {
                "Loading gear from Garmin Connect…"
            };
            ui.add(Label::new(msg).font(TextRole::Caption));
        });
        ui.add_space(8.0);
    }

    let query = app.gear_search.trim().to_ascii_lowercase();
    let show_retired = app.gear_show_retired;
    let filtered_indices: Vec<usize> = app
        .garmin_gear
        .iter()
        .enumerate()
        .filter(|(_, g)| {
            if !show_retired && g.is_retired() {
                return false;
            }
            if !query.is_empty() {
                return g.name.to_ascii_lowercase().contains(&query)
                    || g.brand.to_ascii_lowercase().contains(&query)
                    || g.model.to_ascii_lowercase().contains(&query)
                    || g.display_type().to_ascii_lowercase().contains(&query)
                    || g.notes.to_ascii_lowercase().contains(&query);
            }
            true
        })
        .map(|(i, _)| i)
        .collect();

    let mut trigger_add = false;
    let mut trigger_refresh = false;
    let mut trigger_edit: Option<GearItem> = None;
    let mut trigger_set_default: Option<Option<String>> = None;
    let mut trigger_set_status: Option<(String, bool)> = None;
    let mut trigger_delete_confirm: Option<GearItem> = None;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;

        Toolbar::new().attached().show(ui, |bar| {
            let search_resp = bar.add(
                Input::search(&mut app.gear_search)
                    .placeholder("Filter Garmin gear… (/)")
                    .small()
                    .width(184.0),
            );
            if app.focus_search_requested {
                search_resp.request_focus();
                app.focus_search_requested = false;
            }
            bar.separator();
            bar.add(Toggle::new(&mut app.gear_show_retired, "Show retired").small());

            bar.right(|bar| {
                if bar
                    .button(
                        Button::primary("Add Gear")
                            .icon(ui_icon(Icon::Plus))
                            .small()
                            .disabled(is_busy),
                    )
                    .clicked()
                {
                    trigger_add = true;
                }
                bar.separator();
                if bar
                    .button(
                        Button::icon_only(ui_icon(Icon::RefreshCw))
                            .small()
                            .disabled(is_busy)
                            .tooltip("Reload gear from Garmin Connect"),
                    )
                    .clicked()
                {
                    trigger_refresh = true;
                }
            });
        });

        let columns = [
            Column::new("default", "").width(30.0).resizable(false),
            Column::new("status", "Status").width(104.0),
            Column::new("name", "Nickname").width(190.0),
            Column::new("type", "Type").width(84.0),
            Column::new("model", "Brand / Model")
                .width(180.0)
                .hide_below(620.0),
            Column::new("distance", "Distance")
                .width(136.0)
                .hide_below(740.0),
            Column::new("notes", "Notes").fill(),
        ];

        let imperial = app.settings.imperial_units;
        let default_id = app.settings.default_garmin_gear_id.as_deref();
        let mut double_clicked_idx: Option<usize> = None;

        struct GarminGearDelegate<'a> {
            items: &'a [GearItem],
            indices: &'a [usize],
            default_id: Option<&'a str>,
            imperial: bool,
            double_clicked: &'a mut Option<usize>,
        }

        impl TableDelegate for GarminGearDelegate<'_> {
            fn row_count(&self) -> usize {
                self.indices.len()
            }

            fn is_selected(&self, row: usize) -> bool {
                self.indices
                    .get(row)
                    .and_then(|&idx| self.items.get(idx))
                    .is_some_and(|g| self.default_id == Some(g.id.as_str()))
            }

            fn row_response(&mut self, row: usize, response: &egui::Response) {
                if response.double_clicked()
                    && let Some(&idx) = self.indices.get(row)
                {
                    *self.double_clicked = Some(idx);
                }
            }

            fn cell(&mut self, ui: &mut egui::Ui, cell: &TableCell<'_>) {
                let Some(&idx) = self.indices.get(cell.row) else {
                    return;
                };
                let Some(item) = self.items.get(idx) else {
                    return;
                };
                let is_default = self.default_id == Some(item.id.as_str());
                let retired = item.is_retired();
                let muted = tokens(ui.ctx()).colors.muted_foreground;

                match cell.column {
                    0 => {
                        if is_default {
                            let accent = tokens(ui.ctx()).colors.primary.background;
                            ui.centered_and_justified(|ui| {
                                ui.add(Icon::Star.size(13.0).color(accent))
                                    .on_hover_text("Default gear for EdgeSync uploads");
                            });
                        }
                    }
                    1 => {
                        if retired {
                            ui.add(Tag::new("Retired").small())
                                .on_hover_text("Retired on Garmin Connect");
                        } else {
                            ui.add(Tag::success("Active").small());
                        }
                    }
                    2 => {
                        let mut tip = format!("{} ({})", item.name, item.display_type());
                        if is_default {
                            tip.push_str("\nDefault gear for EdgeSync uploads");
                        }
                        if !item.first_use_date.is_empty() {
                            tip.push_str(&format!("\nFirst used: {}", item.first_use_date));
                        }
                        tip.push_str("\nDouble-click to edit · Right-click for actions");
                        cell.label(ui, &item.name).on_hover_text(tip);
                    }
                    3 => {
                        cell.label(ui, item.display_type());
                    }
                    4 => {
                        cell.label(ui, item.brand_model());
                    }
                    5 => {
                        let dist_text = format_gear_distance(
                            item.distance_m,
                            item.max_distance_m,
                            self.imperial,
                        );
                        cell.label(ui, &dist_text);
                    }
                    6 => {
                        if item.notes.trim().is_empty() {
                            ui.add(Label::new("—").color(muted));
                        } else {
                            cell.label(ui, item.notes.trim());
                        }
                    }
                    _ => {}
                }
            }

            fn empty_state(&mut self, ui: &mut egui::Ui) -> bool {
                crate::ui::rides::paint_table_empty_state(
                    ui,
                    Icon::Star,
                    "No Garmin Connect gear found",
                    "Click 'Add Gear' to create a bike, unicycle, or other equipment on \
                     Garmin Connect, or adjust the filter.",
                );
                true
            }
        }

        let available_h = (ui.available_height() - 4.0).max(200.0);
        let table_loading = app.garmin_gear_loading && app.garmin_gear.is_empty();
        let mut table_state = std::mem::take(&mut app.gear_table_state);
        let table_resp = {
            let mut delegate = GarminGearDelegate {
                items: &app.garmin_gear,
                indices: &filtered_indices,
                default_id,
                imperial,
                double_clicked: &mut double_clicked_idx,
            };
            Table::new(&mut table_state, &columns)
                .style(&GearTableStyle)
                .attached_top(true)
                .app_selection(true)
                .loading(table_loading)
                .max_height(available_h)
                .scrollbar_mode(ScrollbarMode::Always)
                .show(ui, &mut delegate)
        };
        app.gear_table_state = table_state;

        if let Some(idx) = double_clicked_idx
            && let Some(item) = app.garmin_gear.get(idx).cloned()
        {
            trigger_edit = Some(item);
        }

        let menu_id = egui::Id::unique("edgesync-garmin-gear-menu");
        if let Some(row) = table_resp.secondary_clicked
            && let Some(&idx) = filtered_indices.get(row)
            && let Some(item) = app.garmin_gear.get(idx)
        {
            app.gear_context_id = Some(item.id.clone());
            let pos = ui
                .ctx()
                .input(|i| i.pointer.interact_pos())
                .unwrap_or_else(|| table_resp.response.rect.center());
            Menu::open_at(ui.ctx(), menu_id, pos);
        }

        if egui::Popup::is_id_open(ui.ctx(), menu_id) {
            if let Some(target_id) = app.gear_context_id.clone()
                && let Some(item) = app.garmin_gear.iter().find(|g| g.id == target_id).cloned()
            {
                let is_default =
                    app.settings.default_garmin_gear_id.as_deref() == Some(item.id.as_str());
                let retired = item.is_retired();
                let aside = format!("{} · {}", item.display_type(), item.brand_model());

                Menu::new().id(menu_id).min_width(220.0).show_context(
                    &table_resp.response,
                    |menu| {
                        menu.header(item.name.as_str(), Some(aside.as_str()));
                        menu.separator();

                        if is_default {
                            if menu
                                .add(
                                    MenuItem::new("Clear as Default")
                                        .icon(ui_icon(Icon::X))
                                        .disabled(is_busy),
                                )
                                .clicked()
                            {
                                trigger_set_default = Some(None);
                            }
                        } else if menu
                            .add(
                                MenuItem::new("Set as Default Gear")
                                    .icon(ui_icon(Icon::Star))
                                    .disabled(is_busy || retired),
                            )
                            .clicked()
                        {
                            trigger_set_default = Some(Some(item.id.clone()));
                        }

                        if menu
                            .add(
                                MenuItem::new("Edit Gear…")
                                    .icon(ui_icon(Icon::Pencil))
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_edit = Some(item.clone());
                        }

                        menu.separator();

                        if retired {
                            if menu
                                .add(
                                    MenuItem::new("Reactivate Gear")
                                        .icon(ui_icon(Icon::CircleCheck))
                                        .disabled(is_busy),
                                )
                                .clicked()
                            {
                                trigger_set_status = Some((item.id.clone(), false));
                            }
                        } else if menu
                            .add(
                                MenuItem::new("Retire Gear")
                                    .icon(ui_icon(Icon::CircleX))
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_set_status = Some((item.id.clone(), true));
                        }

                        if menu
                            .add(
                                MenuItem::new("Delete from Garmin Connect…")
                                    .icon(ui_icon(Icon::Trash2))
                                    .destructive()
                                    .disabled(is_busy),
                            )
                            .clicked()
                        {
                            trigger_delete_confirm = Some(item.clone());
                        }
                    },
                );
            }
        } else {
            app.gear_context_id = None;
        }
    });

    if trigger_add {
        app.open_add_gear_dialog();
    }
    if trigger_refresh {
        app.refresh_garmin_gear();
    }
    if let Some(item) = trigger_edit {
        app.open_edit_gear_dialog(&item);
    }
    if let Some(default_opt) = trigger_set_default {
        app.set_default_garmin_gear(default_opt);
    }
    if let Some((uuid, retire)) = trigger_set_status {
        app.set_garmin_gear_status(uuid, retire);
    }
    if let Some(item) = trigger_delete_confirm {
        app.pending_delete_gear = Some(item);
    }
}

fn show_strava_gear(app: &mut EdgeSyncApp, ui: &mut egui::Ui) {
    if !matches!(app.strava_state, StravaAuthState::Connected { .. }) {
        Empty::new()
            .icon(ui_icon(Icon::Globe))
            .title("Strava Not Connected")
            .description(
                "Connect your Strava API v3 account in Settings to view your Strava bikes and \
                 choose a default bike for direct Strava uploads.",
            )
            .min_height(300.0)
            .show(ui, |ui| {
                if ui
                    .add(Button::primary("Open Strava Settings").icon(ui_icon(Icon::Settings)))
                    .clicked()
                {
                    app.navigate_to(ActiveTab::Settings);
                }
            });
        return;
    }

    Alert::info(
        "Strava API v3 is read-only for gear management. Add, edit, or retire bikes on \
         strava.com/settings/gear, then click Refresh here to update the list.",
    )
    .title("Read-Only via Strava API")
    .show(ui);
    ui.add_space(10.0);

    let is_busy = app.strava_busy;
    let query = app.gear_search.trim().to_ascii_lowercase();
    let filtered_indices: Vec<usize> = app
        .strava_bikes
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            if !query.is_empty() {
                return b.name.to_ascii_lowercase().contains(&query);
            }
            true
        })
        .map(|(i, _)| i)
        .collect();

    let mut trigger_refresh = false;
    let mut trigger_open_strava = false;
    let mut trigger_set_default: Option<Option<String>> = None;

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;

        Toolbar::new().attached().show(ui, |bar| {
            let search_resp = bar.add(
                Input::search(&mut app.gear_search)
                    .placeholder("Filter Strava bikes… (/)")
                    .small()
                    .width(184.0),
            );
            if app.focus_search_requested {
                search_resp.request_focus();
                app.focus_search_requested = false;
            }

            bar.right(|bar| {
                if bar
                    .button(
                        Button::new("Manage on Strava")
                            .icon(ui_icon(Icon::ExternalLink))
                            .small(),
                    )
                    .clicked()
                {
                    trigger_open_strava = true;
                }
                bar.separator();
                if bar
                    .button(
                        Button::icon_only(ui_icon(Icon::RefreshCw))
                            .small()
                            .disabled(is_busy)
                            .tooltip("Reload bikes from Strava"),
                    )
                    .clicked()
                {
                    trigger_refresh = true;
                }
            });
        });

        let columns = [
            Column::new("default", "").width(30.0).resizable(false),
            Column::new("status", "Status").width(116.0),
            Column::new("name", "Bike / Name").fill(),
            Column::new("distance", "Distance").width(136.0),
        ];

        let imperial = app.settings.imperial_units;
        let default_id = app.settings.default_strava_gear_id.as_deref();
        let mut double_clicked_idx: Option<usize> = None;

        struct StravaGearDelegate<'a> {
            items: &'a [GearItem],
            indices: &'a [usize],
            default_id: Option<&'a str>,
            imperial: bool,
            double_clicked: &'a mut Option<usize>,
        }

        impl TableDelegate for StravaGearDelegate<'_> {
            fn row_count(&self) -> usize {
                self.indices.len()
            }

            fn is_selected(&self, row: usize) -> bool {
                self.indices
                    .get(row)
                    .and_then(|&idx| self.items.get(idx))
                    .is_some_and(|g| self.default_id == Some(g.id.as_str()))
            }

            fn row_response(&mut self, row: usize, response: &egui::Response) {
                if response.double_clicked()
                    && let Some(&idx) = self.indices.get(row)
                {
                    *self.double_clicked = Some(idx);
                }
            }

            fn cell(&mut self, ui: &mut egui::Ui, cell: &TableCell<'_>) {
                let Some(&idx) = self.indices.get(cell.row) else {
                    return;
                };
                let Some(item) = self.items.get(idx) else {
                    return;
                };
                let is_default = self.default_id == Some(item.id.as_str());

                match cell.column {
                    0 => {
                        if is_default {
                            let accent = tokens(ui.ctx()).colors.primary.background;
                            ui.centered_and_justified(|ui| {
                                ui.add(Icon::Star.size(13.0).color(accent))
                                    .on_hover_text("Default Strava bike for EdgeSync uploads");
                            });
                        }
                    }
                    1 => {
                        if item.is_retired() {
                            ui.add(Tag::new("Retired").small());
                        } else if item.primary {
                            ui.add(Tag::info("Primary").small())
                                .on_hover_text("Primary bike configured on Strava");
                        } else {
                            ui.add(Tag::success("Active").small());
                        }
                    }
                    2 => {
                        let tip = if is_default {
                            "Default Strava bike for EdgeSync uploads\nDouble-click or right-click to change"
                        } else {
                            "Double-click or right-click to set as EdgeSync default"
                        };
                        cell.label(ui, &item.name).on_hover_text(tip);
                    }
                    3 => {
                        let dist = format_gear_distance(item.distance_m, None, self.imperial);
                        cell.label(ui, &dist);
                    }
                    _ => {}
                }
            }

            fn empty_state(&mut self, ui: &mut egui::Ui) -> bool {
                crate::ui::rides::paint_table_empty_state(
                    ui,
                    Icon::Globe,
                    "No Strava bikes found",
                    "Add bikes on strava.com/settings/gear and click Refresh.",
                );
                true
            }
        }

        let available_h = (ui.available_height() - 4.0).max(200.0);
        let table_loading = app.strava_busy && app.strava_bikes.is_empty();
        let mut table_state = std::mem::take(&mut app.gear_table_state);
        let table_resp = {
            let mut delegate = StravaGearDelegate {
                items: &app.strava_bikes,
                indices: &filtered_indices,
                default_id,
                imperial,
                double_clicked: &mut double_clicked_idx,
            };
            Table::new(&mut table_state, &columns)
                .style(&GearTableStyle)
                .attached_top(true)
                .app_selection(true)
                .loading(table_loading)
                .max_height(available_h)
                .scrollbar_mode(ScrollbarMode::Always)
                .show(ui, &mut delegate)
        };
        app.gear_table_state = table_state;

        if let Some(idx) = double_clicked_idx
            && let Some(item) = app.strava_bikes.get(idx)
        {
            let is_default = default_id == Some(item.id.as_str());
            trigger_set_default = Some(if is_default {
                None
            } else {
                Some(item.id.clone())
            });
        }

        let menu_id = egui::Id::unique("edgesync-strava-gear-menu");
        if let Some(row) = table_resp.secondary_clicked
            && let Some(&idx) = filtered_indices.get(row)
            && let Some(item) = app.strava_bikes.get(idx)
        {
            app.gear_context_id = Some(item.id.clone());
            let pos = ui
                .ctx()
                .input(|i| i.pointer.interact_pos())
                .unwrap_or_else(|| table_resp.response.rect.center());
            Menu::open_at(ui.ctx(), menu_id, pos);
        }

        if egui::Popup::is_id_open(ui.ctx(), menu_id) {
            if let Some(target_id) = app.gear_context_id.clone()
                && let Some(item) = app.strava_bikes.iter().find(|g| g.id == target_id).cloned()
            {
                let is_default =
                    app.settings.default_strava_gear_id.as_deref() == Some(item.id.as_str());
                Menu::new().id(menu_id).min_width(210.0).show_context(
                    &table_resp.response,
                    |menu| {
                        menu.header(item.name.as_str(), Some("Strava Bike"));
                        menu.separator();
                        if is_default {
                            if menu
                                .add(MenuItem::new("Clear EdgeSync Default").icon(ui_icon(Icon::X)))
                                .clicked()
                            {
                                trigger_set_default = Some(None);
                            }
                        } else if menu
                            .add(MenuItem::new("Set as EdgeSync Default").icon(ui_icon(Icon::Star)))
                            .clicked()
                        {
                            trigger_set_default = Some(Some(item.id.clone()));
                        }
                        menu.separator();
                        menu.link("Manage on Strava", STRAVA_GEAR_SETTINGS_URL);
                    },
                );
            }
        } else {
            app.gear_context_id = None;
        }
    });

    if trigger_refresh {
        app.refresh_strava_gear();
    }
    if trigger_open_strava {
        app.open_url(STRAVA_GEAR_SETTINGS_URL);
    }
    if let Some(default_opt) = trigger_set_default {
        app.set_default_strava_gear(default_opt);
    }
}

/// Renders the Add / Edit Garmin Gear modal and Delete Gear confirmation dialog.
pub fn show_dialogs(app: &mut EdgeSyncApp, ctx: &egui::Context) {
    // 1. Add / Edit Garmin Gear dialog
    if let Some(mut form) = app.gear_editor.clone() {
        let is_edit = form.editing_uuid.is_some();
        let title = if is_edit {
            "Edit Garmin Connect Gear"
        } else {
            "Add Garmin Connect Gear"
        };
        let save_label = if is_edit { "Save Changes" } else { "Add Gear" };
        let muted = tokens(ctx).colors.muted_foreground;
        let dist_unit = if app.settings.imperial_units {
            "mi"
        } else {
            "km"
        };
        let busy = app.garmin_gear_mutating;
        let can_save = !form.name.trim().is_empty();

        let mut open = true;
        let mut trigger_save = false;
        let mut trigger_cancel = false;

        Dialog::new("garmin-gear-editor-dialog")
            .title(title)
            .width(500.0)
            .footer(|ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                Button::primary(save_label)
                                    .icon(ui_icon(Icon::Check))
                                    .loading(busy)
                                    .disabled(busy || !can_save),
                            )
                            .clicked()
                        {
                            trigger_save = true;
                        }
                        if ui.add(Button::new("Cancel").disabled(busy)).clicked() {
                            trigger_cancel = true;
                        }
                    });
                });
            })
            .show(ctx, &mut open, |ui| {
                if let Some(err) = app.gear_editor_error.as_deref() {
                    Alert::new(err).tint(Tint::Danger).show(ui);
                    ui.add_space(8.0);
                }

                ui.add(Label::new("Gear Type").font(TextRole::Caption));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for &(wire, label) in GARMIN_GEAR_TYPES {
                        let sel = gear_type_matches(form.gear_type.as_str(), wire);
                        let btn = if sel {
                            Button::primary(label).small()
                        } else {
                            Button::new(label).small()
                        };
                        if ui.add(btn.disabled(busy)).clicked() {
                            form.gear_type = wire.to_owned();
                        }
                    }
                });

                ui.add_space(10.0);
                ui.add(Label::new("Nickname *").font(TextRole::Caption));
                ui.add_space(3.0);
                ui.add(
                    Input::new(&mut form.name)
                        .placeholder("e.g. 36\" Distance Unicycle")
                        .width(ui.available_width()),
                );

                ui.add_space(10.0);
                let half_w = ((ui.available_width() - 12.0) / 2.0).max(140.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.add(Label::new("Brand").font(TextRole::Caption));
                        ui.add_space(3.0);
                        let brand_groups =
                            grouped_garmin_brands(&form.gear_type, &app.garmin_gear, &form.brand);
                        let mut picker = Picker::new("garmin-gear-brand", &mut form.brand)
                            .searchable(true)
                            .search_placeholder("Filter brands…")
                            .width(half_w)
                            .menu_max_height(260.0)
                            .disabled(busy);
                        for (section, brands) in &brand_groups {
                            picker = picker.group(
                                section.as_str(),
                                brands
                                    .iter()
                                    .map(|b| PickerOption::new(b.clone(), b.as_str())),
                            );
                        }
                        ui.add(picker);
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add(Label::new("Model").font(TextRole::Caption));
                        ui.add_space(3.0);
                        ui.add(
                            Input::new(&mut form.model)
                                .placeholder("e.g. Oracle 36")
                                .width(half_w),
                        );
                    });
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.add(Label::new("First Use Date (YYYY-MM-DD)").font(TextRole::Caption));
                        ui.add_space(3.0);
                        ui.add(
                            Input::new(&mut form.first_use_date)
                                .placeholder("2026-01-01")
                                .width(half_w),
                        );
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add(
                            Label::new(format!("Max Distance Alert ({dist_unit}, optional)"))
                                .font(TextRole::Caption),
                        );
                        ui.add_space(3.0);
                        ui.add(
                            Input::new(&mut form.max_distance_input)
                                .placeholder("Leave blank for none")
                                .width(half_w),
                        );
                    });
                });

                ui.add_space(10.0);
                ui.add(Label::new("Notes (optional)").font(TextRole::Caption));
                ui.add_space(3.0);
                ui.add(
                    Textarea::new(&mut form.notes)
                        .placeholder("Tire size, crank length, maintenance notes…")
                        .rows(3)
                        .width(ui.available_width()),
                );

                ui.add_space(4.0);
                ui.add(
                    Label::new("Changes sync directly with your Garmin Connect account.")
                        .font(TextRole::Caption)
                        .color(muted),
                );
            });

        if trigger_cancel || (!open && !busy) {
            app.gear_editor = None;
            app.gear_editor_error = None;
        } else {
            app.gear_editor = Some(form);
            if trigger_save {
                app.submit_gear_editor();
            }
        }
    }

    // 2. Delete Garmin Gear confirmation dialog
    if let Some(item) = app.pending_delete_gear.clone() {
        let mut open = true;
        let resp = AlertDialog::new("delete-garmin-gear-confirm")
            .icon(ui_icon(Icon::Trash2))
            .title(format!("Delete \"{}\" from Garmin Connect?", item.name))
            .description(
                "This permanently removes the gear item from your Garmin Connect account. If you \
                 want to keep its historical mileage, use 'Retire Gear' instead.",
            )
            .confirm()
            .destructive()
            .ok_text("Delete Permanently")
            .cancel_text("Cancel")
            .centered()
            .show(ctx, &mut open);

        match resp.action {
            Some(AlertDialogAction::Ok) => {
                app.pending_delete_gear = None;
                app.delete_garmin_gear(item.id);
            }
            Some(AlertDialogAction::Cancel) => {
                app.pending_delete_gear = None;
            }
            None if !open => {
                app.pending_delete_gear = None;
            }
            None => {}
        }
    }
}

fn format_gear_distance(
    distance_m: Option<f64>,
    max_distance_m: Option<f64>,
    imperial: bool,
) -> String {
    match (distance_m, max_distance_m.filter(|&m| m > 0.0)) {
        (Some(d), Some(max_d)) => format!(
            "{} / {}",
            fit::format_distance(Some(d), imperial),
            fit::format_distance(Some(max_d), imperial)
        ),
        (Some(d), None) => fit::format_distance(Some(d), imperial),
        (None, Some(max_d)) => format!("0 / {}", fit::format_distance(Some(max_d), imperial)),
        (None, None) => "—".to_owned(),
    }
}

struct GearTableStyle;

impl TableStyle for GearTableStyle {
    fn paint_row(&self, row: &TableRowConfiguration<'_>) {
        let theme = row.theme;
        let accent = theme.primary.background;
        let fill = if row.state.selected {
            let alpha = if row.state.hovered { 0.24 } else { 0.16 };
            accent.gamma_multiply(alpha)
        } else if row.state.hovered {
            theme.table.hover.gamma_multiply(0.55)
        } else if row.state.striped {
            theme.table.even
        } else {
            egui::Color32::TRANSPARENT
        };
        row.paint_fill(fill);
        row.paint_divider(theme.table.row_border);
        if row.state.selected {
            let bar = egui::Rect::from_min_size(row.rect.min, egui::vec2(3.0, row.rect.height()));
            row.painter()
                .rect_filled(bar, egui::CornerRadius::ZERO, accent);
        }
    }

    fn paint_header(&self, header: &TableHeaderConfiguration<'_>) {
        header.paint_title(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_bike_brands_alphabetically_with_section_headers() {
        let groups = grouped_garmin_brands("BIKE", &[], "Other");
        let headers: Vec<&str> = groups.iter().map(|(h, _)| h.as_str()).collect();
        assert_eq!(headers.first(), Some(&"#"));
        assert!(headers.contains(&"C"));
        assert!(headers.contains(&"O"));
        assert!(headers.windows(2).all(|w| w[0] < w[1]));

        let c_group = groups
            .iter()
            .find(|(h, _)| h == "C")
            .map(|(_, items)| items.as_slice())
            .expect("C section");
        assert!(c_group.iter().any(|b| b == "Cannondale"));
    }
}
