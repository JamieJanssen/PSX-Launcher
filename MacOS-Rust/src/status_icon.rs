use image::imageops::FilterType;
use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverallStatus { Off, Partial, Running }

pub fn overall_status(states: impl IntoIterator<Item = OverallStatus>) -> OverallStatus {
    let mut overall = OverallStatus::Off;
    for state in states {
        match state {
            OverallStatus::Partial => return OverallStatus::Partial,
            OverallStatus::Running => overall = OverallStatus::Running,
            OverallStatus::Off => {}
        }
    }
    overall
}

#[derive(Clone, Copy)]
pub enum TrayAction { Show, Settings, Quit }

pub struct StatusIcon {
    tray: TrayIcon,
    icons: [Icon; 3],
    status: OverallStatus,
}

impl StatusIcon {
    pub fn new(on_click: impl Fn(TrayAction) + Send + Sync + 'static) -> Result<Self, String> {
        // Rasterize the actual repository ICNS at build time, retaining its colors.
        let base = image::load_from_memory(include_bytes!(concat!(env!("OUT_DIR"), "/status-icon.png")))
            .map_err(|e| e.to_string())?
            .resize_exact(64, 64, FilterType::Lanczos3)
            .to_rgba8();
        let make_icon = |color: [u8; 3]| -> Result<Icon, String> {
            let mut pixels = base.clone();
            // High-resolution lower-right badge with a dark outline.
            for y in 0..64 {
                for x in 0..64 {
                    let distance = ((x as f32 + 0.5 - 51.0).powi(2)
                        + (y as f32 + 0.5 - 51.0).powi(2)).sqrt();
                    if distance < 12.0 {
                        let rgb = if distance < 9.5 { color } else { [23, 25, 28] };
                        let alpha = (12.0 - distance).clamp(0.0, 1.0);
                        let pixel = pixels.get_pixel_mut(x, y);
                        for channel in 0..3 {
                            pixel[channel] = (rgb[channel] as f32 * alpha
                                + pixel[channel] as f32 * (1.0 - alpha)).round() as u8;
                        }
                        pixel[3] = (255.0 * alpha + pixel[3] as f32 * (1.0 - alpha)).round() as u8;
                    }
                }
            }
            Icon::from_rgba(pixels.into_raw(), 64, 64).map_err(|e| e.to_string())
        };
        let icons = [
            Icon::from_rgba(base.clone().into_raw(), 64, 64).map_err(|e| e.to_string())?,
            make_icon([231,168,75])?,
            make_icon([84,200,120])?,
        ];
        let menu = Menu::new();
        let show = MenuItem::new("Show Launcher", true, None);
        let settings = MenuItem::new("Settings…", true, None);
        let quit = MenuItem::new("Quit", true, None);
        menu.append_items(&[&show, &settings, &quit]).map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("PSX Launcher — no configured apps running; click to show")
            .with_icon(icons[0].clone())
            .with_icon_as_template(false)
            .with_menu_on_left_click(false)
            .build().map_err(|e| e.to_string())?;
        let on_click = Arc::new(on_click);
        let on_menu = Arc::clone(&on_click);
        let (show, settings, quit) = (show.id().clone(), settings.id().clone(), quit.id().clone());
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id == show { on_menu(TrayAction::Show); }
            else if event.id == settings { on_menu(TrayAction::Settings); }
            else if event.id == quit { on_menu(TrayAction::Quit); }
        }));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(event, TrayIconEvent::Click {
                button: MouseButton::Left, button_state: MouseButtonState::Up, ..
            }) { on_click(TrayAction::Show); }
        }));
        Ok(Self { tray, icons, status: OverallStatus::Off })
    }

    pub fn update(&mut self, status: OverallStatus) {
        if self.status == status { return; }
        let (index, label) = match status {
            OverallStatus::Off => (0, "no configured apps running"),
            OverallStatus::Partial => (1, "an active button is partially running"),
            OverallStatus::Running => (2, "all active buttons are fully running"),
        };
        if self.tray.set_icon(Some(self.icons[index].clone())).is_ok() {
            self.status = status;
        }
        let _ = self.tray.set_tooltip(Some(format!("PSX Launcher — {label}; click to show")));
    }
}

#[cfg(test)]
mod tests {
    use super::{OverallStatus::*, overall_status};

    #[test]
    fn off_buttons_do_not_prevent_green() {
        assert_eq!(overall_status([Running, Off]), Running);
    }

    #[test]
    fn any_partial_button_is_orange() {
        assert_eq!(overall_status([Running, Partial, Off]), Partial);
        assert_eq!(overall_status([Partial]), Partial);
    }

    #[test]
    fn no_active_buttons_means_no_badge() {
        assert_eq!(overall_status([Off, Off]), Off);
        assert_eq!(overall_status([]), Off);
    }
}
