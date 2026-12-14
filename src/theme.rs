//! Live Omarchy theme integration, preset palettes, and animated colour transitions
//! powered by `fastframe-theme` and mapped into `fastframe-ui`.

use std::path::PathBuf;

use egui::Color32;
use fastframe_shell::Waker;
use fastframe_theme::{
    Base, Catalog, DesktopThemes, Palette as ThemePalette, PaletteBase, Reveal, Transition,
};
use fastframe_ui::{BaseColors, Colors, Look, Theme};
use serde::{Deserialize, Serialize};

/// App slug used for Omarchy templates, hooks, and single-instance commands.
pub const APP_SLUG: &str = "edgesync";

/// Bundled Omarchy theme template matching `fastframe_theme::omarchy::BASE_TEMPLATE`.
pub const OMARCHY_TEMPLATE: &str = include_str!("../contrib/omarchy/edgesync.json.tpl");

/// Sixteen-colour palette compatible with `fastframe-theme` presets and Omarchy templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    pub dark: bool,
    pub window: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub outline: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub overlay: Color32,
    pub shadow: Color32,
}

impl Palette {
    /// Default dark palette (clean slate with Garmin-inspired sky blue accent).
    #[must_use]
    pub fn dark() -> Self {
        let base = BaseColors::neutral(true);
        Self {
            dark: true,
            window: base.window,
            panel: base.panel,
            surface: base.surface,
            surface_hover: base.surface_hover,
            surface_active: base.surface_active,
            outline: base.outline,
            text: base.text,
            secondary: base.secondary,
            dim: Color32::from_rgb(0x73, 0x73, 0x73),
            accent: Color32::from_rgb(0x0e, 0xa5, 0xe9),
            accent_hover: Color32::from_rgb(0x38, 0xbd, 0xf8),
            on_accent: Color32::from_rgb(0x09, 0x09, 0x0b),
            danger: base.danger,
            warning: base.warning,
            overlay: base.popover,
            shadow: base.scrim,
        }
    }

    /// Default light palette.
    #[must_use]
    pub fn light() -> Self {
        let base = BaseColors::neutral(false);
        Self {
            dark: false,
            window: base.window,
            panel: base.panel,
            surface: base.surface,
            surface_hover: base.surface_hover,
            surface_active: base.surface_active,
            outline: base.outline,
            text: base.text,
            secondary: base.secondary,
            dim: Color32::from_rgb(0x73, 0x73, 0x73),
            accent: Color32::from_rgb(0x02, 0x84, 0xc7),
            accent_hover: Color32::from_rgb(0x03, 0x69, 0xa1),
            on_accent: Color32::WHITE,
            danger: base.danger,
            warning: base.warning,
            overlay: base.popover,
            shadow: base.scrim,
        }
    }

    /// Converts this palette into `fastframe_ui::Colors`.
    #[must_use]
    pub fn into_ui_colors(self, name: &str) -> Colors {
        let base = BaseColors {
            window: self.window,
            panel: self.panel,
            surface: self.surface,
            surface_hover: self.surface_hover,
            surface_active: self.surface_active,
            outline: self.outline,
            text: self.text,
            secondary: self.secondary,
            accent: self.accent,
            accent_hover: self.accent_hover,
            on_accent: self.on_accent,
            danger: self.danger,
            warning: self.warning,
            popover: self.overlay,
            scrim: self.shadow,
        };
        Colors::from_base(name, self.dark, &base)
    }
}

impl ThemePalette for Palette {
    fn base(base: Base) -> Self {
        match base {
            Base::Dark => Self::dark(),
            Base::Light => Self::light(),
        }
    }

    fn set(&mut self, name: &str, color: Color32) -> bool {
        match name {
            "window" => self.window = color,
            "panel" => self.panel = color,
            "surface" => self.surface = color,
            "surface_hover" => self.surface_hover = color,
            "surface_active" => self.surface_active = color,
            "outline" => self.outline = color,
            "text" => self.text = color,
            "secondary" => self.secondary = color,
            "dim" => self.dim = color,
            "accent" => self.accent = color,
            "accent_hover" => self.accent_hover = color,
            "on_accent" => self.on_accent = color,
            "danger" => self.danger = color,
            "warning" => self.warning = color,
            "overlay" => self.overlay = color,
            "shadow" => self.shadow = color,
            _ => return false,
        }
        true
    }
}

impl PaletteBase for Palette {
    fn palette_base(&self) -> Base {
        Base::from_dark(self.dark)
    }
}

/// Manages theme loading, live Omarchy watching, and animated reveal transitions.
pub struct ThemeManager {
    pub catalog: Catalog<Palette>,
    themes_dir: PathBuf,
    waker: Waker,
    applied: Option<(String, Palette)>,
    transition: Transition,
}

impl ThemeManager {
    /// Creates a new `ThemeManager` with Omarchy integration and built-in presets enabled.
    #[must_use]
    pub fn new(themes_dir: PathBuf, selected: Option<String>, waker: Waker) -> Self {
        let mut catalog = Catalog::default();
        catalog.enable_desktop_themes(DesktopThemes {
            slug: APP_SLUG,
            omarchy_template: OMARCHY_TEMPLATE,
            omarchy_previous_templates: &[],
            presets: true,
        });

        let mut manager = Self {
            catalog,
            themes_dir,
            waker,
            applied: None,
            transition: Transition::new(Reveal::Band),
        };
        manager.reload(selected);
        manager
    }

    /// Starts or restarts a background theme scan (including live Omarchy theme).
    pub fn reload(&mut self, selected: Option<String>) {
        let waker = self.waker.clone();
        self.catalog
            .start(self.themes_dir.clone(), selected, move || {
                waker.wake();
            });
    }

    /// Resets per-window state when the window is recreated from the tray.
    pub fn reset_window(&mut self) {
        self.applied = None;
        self.transition = Transition::new(Reveal::Band);
    }

    /// Polls for theme directory or Omarchy changes; returns `true` when updated.
    pub fn poll(&mut self, selected: Option<String>) -> bool {
        if self.catalog.needs_reload() {
            self.reload(selected);
        }
        self.catalog.poll()
    }

    /// Resolves the desired `(display_name, Palette)` for the user's current selection.
    #[must_use]
    pub fn resolve(
        &self,
        follow_system: bool,
        dark_mode: bool,
        selected: Option<&str>,
        system_dark: bool,
    ) -> (String, Palette) {
        if follow_system {
            if let Some(omarchy) = self.catalog.system_theme() {
                return (
                    fastframe_theme::display_name(&omarchy.filename).to_owned(),
                    omarchy.palette,
                );
            }
            return if system_dark {
                ("Default Dark".to_owned(), Palette::dark())
            } else {
                ("Default Light".to_owned(), Palette::light())
            };
        }

        if let Some(filename) = selected
            && let Some(found) = self.catalog.find(filename)
        {
            return (
                fastframe_theme::display_name(&found.filename).to_owned(),
                found.palette,
            );
        }

        if dark_mode {
            ("Default Dark".to_owned(), Palette::dark())
        } else {
            ("Default Light".to_owned(), Palette::light())
        }
    }

    /// Applies the resolved palette to `egui` and `fastframe-ui`, animating changes with
    /// Omarchy's band reveal transition.
    pub fn sync_to_ctx(
        &mut self,
        ctx: &egui::Context,
        follow_system: bool,
        dark_mode: bool,
        selected: Option<&str>,
    ) {
        let system_dark = ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark;
        let wanted = self.resolve(follow_system, dark_mode, selected, system_dark);

        match &self.applied {
            None => {
                // First frame on a fresh window: apply directly without a transition flash.
                apply_palette(ctx, &wanted.0, wanted.1);
                self.applied = Some(wanted);
            }
            Some(current) if *current != wanted => {
                self.transition.begin(ctx);
                if !self.transition.holding(ctx) {
                    apply_palette(ctx, &wanted.0, wanted.1);
                    self.applied = Some(wanted);
                }
            }
            _ => {}
        }
    }

    /// Paints any active theme reveal transition over the finished UI frame.
    pub fn paint_transition(&mut self, ctx: &egui::Context) {
        self.transition.paint(ctx);
    }

    /// Name of the currently applied theme for display in the status bar.
    #[must_use]
    pub fn active_name(&self) -> &str {
        self.applied
            .as_ref()
            .map(|(name, _)| name.as_str())
            .unwrap_or("Default")
    }

    /// Whether the currently applied palette is a dark theme.
    #[must_use]
    pub fn active_is_dark(&self) -> bool {
        self.applied.as_ref().map(|(_, p)| p.dark).unwrap_or(true)
    }
}

fn apply_palette(ctx: &egui::Context, name: &str, palette: Palette) {
    let colors = palette.into_ui_colors(name);
    let theme = Theme::uniform(name, colors);
    ctx.set_theme(if palette.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    fastframe_ui::set_look(ctx, Look::fastframe().egui_visuals(true).with_theme(theme));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_omarchy_template_matches_base_template() {
        assert_eq!(
            OMARCHY_TEMPLATE.trim(),
            fastframe_theme::omarchy::BASE_TEMPLATE.trim()
        );
    }

    #[test]
    fn shipped_omarchy_hook_matches_fastframe_hook_script() {
        let shipped = include_str!("../contrib/omarchy/edgesync-theme");
        assert_eq!(shipped, fastframe_theme::omarchy::hook_script(APP_SLUG));
    }

    #[test]
    fn renders_omarchy_seed_palette() {
        let sample = "\
mode\tdark
background\t#1a1b26
foreground\t#c0caf5
accent\t#7aa2f7
red\t#f7768e
yellow\t#e0af68
";
        let rendered = fastframe_theme::omarchy::render_seed::<Palette>(OMARCHY_TEMPLATE, sample)
            .expect("should render valid palette");
        let parsed = fastframe_theme::parse_palette::<Palette>(&rendered).expect("valid json");
        assert!(parsed.dark);
        assert_eq!(parsed.window, Color32::from_rgb(0x1a, 0x1b, 0x26));
        assert_eq!(parsed.accent, Color32::from_rgb(0x7a, 0xa2, 0xf7));
    }

    #[test]
    fn resolves_follow_system_and_manual_dark_light_modes() {
        let manager = ThemeManager {
            catalog: Catalog::default(),
            themes_dir: PathBuf::new(),
            waker: Waker::default(),
            applied: None,
            transition: Transition::new(Reveal::Band),
        };

        let (name_sys_dark, pal_sys_dark) = manager.resolve(true, false, None, true);
        assert_eq!(name_sys_dark, "Default Dark");
        assert!(pal_sys_dark.dark);

        let (name_sys_light, pal_sys_light) = manager.resolve(true, true, None, false);
        assert_eq!(name_sys_light, "Default Light");
        assert!(!pal_sys_light.dark);

        let (name_manual_light, pal_manual_light) = manager.resolve(false, false, None, true);
        assert_eq!(name_manual_light, "Default Light");
        assert!(!pal_manual_light.dark);

        let (name_manual_dark, pal_manual_dark) = manager.resolve(false, true, None, false);
        assert_eq!(name_manual_dark, "Default Dark");
        assert!(pal_manual_dark.dark);
    }
}
