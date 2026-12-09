use crate::config::{self, AppConfig};
use eframe::egui::{self, Color32, CursorIcon, Key, Pos2, Rect, Sense, Stroke, Vec2, ViewportCommand};
use std::{fs, io::Write, path::PathBuf, process::Command, sync::mpsc, thread};

const KEYS: [&str; 4] = ["path1", "args1", "path2", "args2"];

struct App {
    label: String,
    text: String,
}

pub struct Settings {
    path: PathBuf,
    original: String,
    prefix: String,
    apps: Vec<App>,
    selected: Option<usize>,
    dragging: Option<usize>,
    error: Option<String>,
    picker: Option<mpsc::Receiver<(usize, &'static str, Option<String>)>>,
}

impl Settings {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let original = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut prefix = String::new();
        let mut apps: Vec<App> = Vec::new();
        let mut in_app = false;
        for line in original.trim_start_matches('\u{feff}').split_inclusive('\n') {
            let trimmed = line.trim();
            if let Some(name) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                in_app = !name.trim().eq_ignore_ascii_case("launcher");
                if in_app {
                    apps.push(App { label: name.trim().into(), text: String::new() });
                }
            }
            if in_app {
                let app = apps.last_mut().unwrap();
                if let Some(label) = value(trimmed, "label").map(str::trim).filter(|s| !s.is_empty()) {
                    app.label = label.into();
                }
                app.text.push_str(line);
            } else {
                prefix.push_str(line);
            }
        }
        let selected = (!apps.is_empty()).then_some(0);
        Ok(Self { path, original, prefix, apps, selected, dragging: None, error: None, picker: None })
    }

    fn eol(&self) -> &'static str {
        if self.original.contains("\r\n") { "\r\n" } else { "\n" }
    }

    fn save(&self) -> Result<AppConfig, String> {
        let mut text = String::new();
        if self.original.starts_with('\u{feff}') { text.push('\u{feff}'); }
        text.push_str(&self.prefix);
        for app in &self.apps {
            if !text.is_empty() && !text.ends_with('\n') { text.push_str(self.eol()); }
            text.push_str(&app.text);
        }
        let parsed = config::parse_config(self.path.clone(), &text)?;
        if fs::read_to_string(&self.path).map_err(|e| e.to_string())? != self.original {
            return Err("The INI changed on disk. Reopen Settings before saving.".into());
        }
        let temp = self.path.with_extension(format!("ini.{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)
            .map_err(|e| e.to_string())?;
        let written = file.write_all(text.as_bytes());
        drop(file);
        if let Err(error) = written.and_then(|_| fs::rename(&temp, &self.path)) {
            let _ = fs::remove_file(temp);
            return Err(error.to_string());
        }
        Ok(parsed)
    }

    pub fn draw(&mut self, ctx: &egui::Context, busy: bool) -> (bool, Option<AppConfig>) {
        if let Some(result) = self.picker.as_ref().and_then(|picker| picker.try_recv().ok()) {
            self.picker = None;
            if let (index, key, Some(path)) = result {
                let eol = self.eol();
                set_field(&mut self.apps[index].text, key, &path, eol);
            }
        }
        let mut close = ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape));
        let mut updated = None;
        egui::TopBottomPanel::bottom("settings-footer").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy && self.dragging.is_none() && self.picker.is_none(), egui::Button::new("Save")).clicked() {
                    match self.save() {
                        Ok(config) => { updated = Some(config); close = true; }
                        Err(error) => self.error = Some(error),
                    }
                }
                if ui.button("Cancel").clicked() { close = true; }
                if self.picker.is_some() { ui.label("Finish choosing a file to save."); }
                else if busy { ui.label("Wait for the current launch or quit action."); }
            });
            if let Some(error) = &self.error { ui.colored_label(Color32::LIGHT_RED, error.as_str()); }
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(190.0);
                    ui.label("Apps — drag to reorder");
                    let list_height = ui.available_height().max(0.0);
                    egui::ScrollArea::vertical().max_height(list_height).show(ui, |ui| {
                        let top = ui.next_widget_position();
                        let mut rows = Vec::new();
                        for (index, app) in self.apps.iter().enumerate() {
                            let sense = if self.picker.is_none() { Sense::click_and_drag() } else { Sense::click() };
                            let (rect, response) = ui.allocate_exact_size(Vec2::new(184.0, 27.0), sense);
                            let response = response.on_hover_cursor(CursorIcon::Grab);
                            if response.clicked() { self.selected = Some(index); }
                            if response.drag_started() { self.dragging = Some(index); self.selected = Some(index); }
                            let fill = if self.selected == Some(index) {
                                ui.visuals().selection.bg_fill
                            } else if response.hovered() { ui.visuals().widgets.hovered.bg_fill }
                            else { ui.visuals().widgets.inactive.bg_fill };
                            ui.painter().rect_filled(rect, 4.0, fill);
                            for dy in [-4.0, 0.0, 4.0] {
                                let left = rect.left_center() + Vec2::new(8.0, dy);
                                ui.painter().line_segment([left, left + Vec2::new(10.0, 0.0)],
                                    Stroke::new(1.0_f32, ui.visuals().text_color()));
                            }
                            ui.painter().text(rect.left_center() + Vec2::new(27.0, 0.0),
                                egui::Align2::LEFT_CENTER, app.label.as_str(),
                                egui::FontId::proportional(13.0), ui.visuals().text_color());
                            rows.push(rect);
                        }
                        if let Some(from) = self.dragging {
                            let (pos, active) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
                            let bounds = Rect::from_min_max(top, Pos2::new(top.x + 184.0, ui.next_widget_position().y + 22.0))
                                .intersect(ui.clip_rect());
                            let slot = pos.filter(|p| bounds.contains(*p)).and_then(|p| {
                                let slot = rows.iter().position(|row| p.y < row.center().y).unwrap_or(rows.len());
                                let y = rows.get(slot).map(|row| row.top() - 1.0)
                                    .or_else(|| rows.last().map(|row| row.bottom() + 1.0))?;
                                ui.painter().line_segment([Pos2::new(bounds.left(), y), Pos2::new(bounds.right(), y)],
                                    Stroke::new(3.0_f32, Color32::from_rgb(89, 180, 255)));
                                Some(slot)
                            });
                            if active { ui.ctx().set_cursor_icon(CursorIcon::Grabbing); }
                            else {
                                self.dragging = None;
                                if let Some(slot) = slot {
                                    let target = slot - (from < slot) as usize;
                                    if target != from {
                                        let item = self.apps.remove(from);
                                        self.apps.insert(target, item);
                                        self.selected = Some(target);
                                    }
                                }
                            }
                        }
                        ui.add_space(18.0);
                    });
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    if let Some(index) = self.selected {
                        let eol = self.eol();
                        let app = &mut self.apps[index];
                        ui.strong(app.label.as_str());
                        for (key, title) in KEYS.into_iter().zip(["App 1 path", "Arguments 1", "App 2 path", "Arguments 2"]) {
                            ui.label(title);
                            let mut field = app.text.lines().rev().find_map(|line| value(line, key)).unwrap_or("").to_string();
                            ui.horizontal(|ui| {
                                let width = if key.starts_with("path") { 295.0 } else { 370.0 };
                                if ui.push_id((index, key), |ui| ui.add(egui::TextEdit::singleline(&mut field)
                                    .desired_width(width))).inner.changed() {
                                    set_field(&mut app.text, key, &field, eol);
                                }
                                if key.starts_with("path") && ui.add_enabled(self.picker.is_none(),
                                    egui::Button::new("Browse…")).clicked() {
                                    let (tx, rx) = mpsc::channel();
                                    self.picker = Some(rx);
                                    let ctx = ctx.clone();
                                    thread::spawn(move || {
                                        let path = Command::new("/usr/bin/osascript")
                                            .args(["-e", "POSIX path of (choose file with prompt \"Choose an app or executable\")"])
                                            .output().ok().filter(|output| output.status.success())
                                            .and_then(|output| String::from_utf8(output.stdout).ok())
                                            .map(|path| path.trim_end_matches(['\r', '\n']).to_string());
                                        let _ = tx.send((index, key, path));
                                        ctx.request_repaint();
                                    });
                                }
                            });
                        }
                    }
                });
            });
        });
        if close { ctx.send_viewport_cmd(ViewportCommand::Close); }
        (close, updated)
    }
}

fn value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (name, value) = line.split_once('=')?;
    name.trim().eq_ignore_ascii_case(key).then_some(value.strip_prefix(' ').unwrap_or(value))
}

fn set_field(text: &mut String, key: &str, value_text: &str, eol: &str) {
    let mut found = false;
    let mut output = String::new();
    for line in text.split_inclusive('\n') {
        if value(line, key).is_some() {
            output.push_str(&format!("{key} = {value_text}{eol}"));
            found = true;
        } else {
            output.push_str(line);
        }
    }
    if !found {
        if !output.ends_with('\n') { output.push_str(eol); }
        output.push_str(&format!("{key} = {value_text}{eol}"));
    }
    *text = output;
}
