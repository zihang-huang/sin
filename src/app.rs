use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use eframe::egui::{
    self, Button, FontData, FontDefinitions, FontFamily, Label, RichText, ScrollArea, Sense,
    TextEdit,
};
use rfd::FileDialog;

use crate::icon::SaveIconPreview;
use crate::memcard::{MemoryCardImage, SaveSummary};
use crate::ps2::Tod;
use crate::save::SaveFile;

#[derive(Clone)]
struct IconViewerState {
    preview: Option<SaveIconPreview>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
    auto_rotate: bool,
    yaw: f32,
    pitch: f32,
}

#[derive(Clone)]
struct SaveEditorState {
    root_index: usize,
    save: SaveFile,
    selected_file_index: Option<usize>,
    hex_buffer: String,
    icon_viewer: IconViewerState,
}

#[derive(Default)]
pub struct SinApp {
    card: Option<MemoryCardImage>,
    saves: Vec<SaveSummary>,
    selected_rows: BTreeSet<usize>,
    save_editor: Option<SaveEditorState>,
    status: String,
    error: Option<String>,
    confirm_delete: bool,
}

impl eframe::App for SinApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Err(error) = self.sync_editor_to_selection() {
            self.error = Some(error.to_string());
        }
        self.top_bar(ctx);
        self.center_panel(ctx);
        self.status_bar(ctx);
        self.error_window(ctx);
        self.delete_confirmation(ctx);
    }
}

impl SinApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_egui(&cc.egui_ctx);
        Self::default()
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open Card").clicked() {
                    self.open_card_dialog();
                }

                let has_card = self.card.is_some();
                let has_selection = !self.selected_rows.is_empty();

                if ui
                    .add_enabled(has_card, Button::new("Import Saves"))
                    .clicked()
                {
                    self.run_action(|app| app.import_saves());
                }
                if ui
                    .add_enabled(has_selection, Button::new("Export Saves"))
                    .clicked()
                {
                    self.run_action(|app| app.export_saves());
                }
                if ui
                    .add_enabled(has_selection, Button::new("Delete Saves"))
                    .clicked()
                {
                    self.confirm_delete = true;
                }
                if ui.add_enabled(has_card, Button::new("Refresh")).clicked() {
                    self.run_action(|app| app.reload_saves());
                }
            });

            ui.add_space(4.0);
            let opened_path = self
                .card
                .as_ref()
                .map(|card| card.path().display().to_string())
                .unwrap_or_else(|| "No memory card opened".to_string());
            ui.add_sized(
                [ui.available_width(), 0.0],
                Label::new(RichText::new(opened_path).small().weak()).truncate(),
            );
        });
    }

    fn center_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("save_list_panel")
            .resizable(true)
            .default_width(420.0)
            .min_width(300.0)
            .show(ctx, |ui| {
                self.save_table(ui);
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.details_panel(ui);
        });
    }

    fn save_table(&mut self, ui: &mut egui::Ui) {
        ui.heading("Saves");
        ui.separator();

        if self.saves.is_empty() {
            ui.add_sized(
                [ui.available_width(), 0.0],
                Label::new("No compatible saves were found on the opened memory card.").wrap(),
            );
            return;
        }

        ScrollArea::vertical()
            .id_salt("save-list-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for row in 0..self.saves.len() {
                    let save = self.saves[row].clone();
                    let selected = self.selected_rows.contains(&row);
                    let title = save_title(&save);
                    let mut checked = selected;
                    let mut checkbox_clicked = false;
                    let frame = if selected {
                        egui::Frame::group(ui.style())
                            .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.20))
                            .stroke(ui.visuals().selection.stroke)
                    } else {
                        egui::Frame::group(ui.style())
                    };

                    let row_ui = frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let checkbox = ui.checkbox(&mut checked, "");
                            checkbox_clicked = checkbox.clicked();
                            if checkbox.changed() {
                                if checked {
                                    self.selected_rows.insert(row);
                                } else {
                                    self.selected_rows.remove(&row);
                                }
                            }

                            ui.vertical(|ui| {
                                ui.add_sized(
                                    [ui.available_width(), 0.0],
                                    Label::new(RichText::new(&save.dirname).strong()).truncate(),
                                );
                                ui.add_sized(
                                    [ui.available_width(), 0.0],
                                    Label::new(RichText::new(title).small().weak()).truncate(),
                                );
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [ui.available_width() * 0.65, 0.0],
                                        Label::new(RichText::new(save.modified).small()).truncate(),
                                    );
                                    ui.add_sized(
                                        [ui.available_width(), 0.0],
                                        Label::new(
                                            RichText::new(format!("{} KB", save.size_bytes / 1024))
                                                .small(),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        });
                    });

                    let response = ui.interact(
                        row_ui.response.rect,
                        ui.make_persistent_id(("save-row", row)),
                        Sense::click(),
                    );
                    if response.clicked() && !checkbox_clicked {
                        self.selected_rows.clear();
                        self.selected_rows.insert(row);
                    }

                    ui.add_space(4.0);
                }
            });
    }

    fn details_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Save Editor");
        ui.separator();

        let Some(row) = self.single_selected_row() else {
            ui.add_sized(
                [ui.available_width(), 0.0],
                Label::new("Select exactly one save to inspect and edit its files.").wrap(),
            );
            return;
        };

        let save = self.saves[row].clone();
        detail_line(ui, "Directory", &save.dirname, false);
        detail_line(ui, "Title", &save.title_line1, true);
        if !save.title_line2.is_empty() {
            detail_line(ui, "Subtitle", &save.title_line2, true);
        }
        detail_line(ui, "Modified", &save.modified, false);
        detail_line(ui, "Files", &save.file_count.to_string(), false);
        detail_line(ui, "Size", &format!("{} KB", save.size_bytes / 1024), false);

        if let Some(editor) = self.save_editor.as_mut() {
            show_icon_metadata(ui, editor);
        }

        ui.separator();

        let Some(editor) = &self.save_editor else {
            ui.add_sized(
                [ui.available_width(), 0.0],
                Label::new("Unable to load the selected save.").wrap(),
            );
            return;
        };

        let mut file_to_select = None;
        ui.heading("Files");
        ScrollArea::vertical()
            .id_salt("save-file-list-scroll")
            .max_height(190.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, (entry, bytes)) in editor.save.files.iter().enumerate() {
                    let selected = editor.selected_file_index == Some(index);
                    let frame = if selected {
                        egui::Frame::group(ui.style())
                            .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.20))
                            .stroke(ui.visuals().selection.stroke)
                    } else {
                        egui::Frame::group(ui.style())
                    };

                    let row_ui = frame.show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.add_sized(
                                [ui.available_width(), 0.0],
                                Label::new(RichText::new(&entry.name).strong()).truncate(),
                            );
                            ui.horizontal(|ui| {
                                ui.add_sized(
                                    [ui.available_width() * 0.35, 0.0],
                                    Label::new(RichText::new(format!("{} B", bytes.len())).small())
                                        .truncate(),
                                );
                                ui.add_sized(
                                    [ui.available_width(), 0.0],
                                    Label::new(RichText::new(entry.modified.display()).small())
                                        .truncate(),
                                );
                            });
                        });
                    });

                    let response = ui.interact(
                        row_ui.response.rect,
                        ui.make_persistent_id(("save-file-row", index)),
                        Sense::click(),
                    );
                    if response.clicked() {
                        file_to_select = Some(index);
                    }

                    ui.add_space(4.0);
                }
            });

        if let Some(index) = file_to_select {
            self.select_editor_file(index);
        }

        let mut export_clicked = false;
        let mut replace_clicked = false;
        let mut apply_clicked = false;
        let mut save_clicked = false;
        let mut reload_clicked = false;

        if let Some(editor) = self.save_editor.as_mut() {
            let Some(file_index) = editor.selected_file_index else {
                ui.add_sized(
                    [ui.available_width(), 0.0],
                    Label::new("Select a file to inspect its contents.").wrap(),
                );
                return;
            };

            let (entry, bytes) = &editor.save.files[file_index];
            ui.separator();
            ui.heading("Selected File");
            detail_line(ui, "Name", &entry.name, true);
            detail_line(ui, "Size", &format!("{} B", bytes.len()), false);
            detail_line(ui, "Created", &entry.created.display(), false);
            detail_line(ui, "Modified", &entry.modified.display(), false);
            ui.horizontal_wrapped(|ui| {
                export_clicked = ui.button("Export File").clicked();
                replace_clicked = ui.button("Replace From Disk").clicked();
                apply_clicked = ui.button("Apply Hex").clicked();
                save_clicked = ui.button("Save To Card").clicked();
                reload_clicked = ui.button("Discard In-Memory Changes").clicked();
            });
            ui.add_sized(
                [ui.available_width(), 0.0],
                Label::new("Edit bytes as hexadecimal pairs separated by whitespace.").wrap(),
            );
            ui.add_sized(
                [ui.available_width(), 260.0],
                TextEdit::multiline(&mut editor.hex_buffer)
                    .id_source("hex-editor")
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY),
            );

            let mut preview = ascii_preview(bytes);
            if !preview.is_empty() {
                ui.separator();
                ui.label("ASCII Preview");
                ui.add(
                    TextEdit::multiline(&mut preview)
                        .id_source("ascii-preview")
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .interactive(false),
                );
            }
        }

        if export_clicked {
            self.run_action(|app| app.export_selected_internal_file());
        }
        if replace_clicked {
            self.run_action(|app| app.replace_selected_internal_file_from_disk());
        }
        if apply_clicked {
            self.run_action(|app| app.apply_editor_hex());
        }
        if save_clicked {
            self.run_action(|app| app.save_editor_to_card());
        }
        if reload_clicked {
            self.run_action(|app| app.reload_editor_from_card());
        }
    }

    fn sync_editor_to_selection(&mut self) -> Result<()> {
        let Some(row) = self.single_selected_row() else {
            self.save_editor = None;
            return Ok(());
        };

        let root_index = self.saves[row].root_index;
        if self
            .save_editor
            .as_ref()
            .is_some_and(|editor| editor.root_index == root_index)
        {
            return Ok(());
        }

        self.load_editor(root_index, None)
    }

    fn load_editor(&mut self, root_index: usize, preferred_file_name: Option<&str>) -> Result<()> {
        let Some(card) = &self.card else {
            self.save_editor = None;
            return Ok(());
        };

        let save = card.export_save(root_index)?;
        let selected_file_index = preferred_file_name
            .and_then(|name| save.files.iter().position(|(entry, _)| entry.name == name))
            .or_else(|| (!save.files.is_empty()).then_some(0));
        let hex_buffer = selected_file_index
            .map(|index| format_hex(&save.files[index].1))
            .unwrap_or_default();
        let icon_viewer = build_icon_viewer(&save);
        self.save_editor = Some(SaveEditorState {
            root_index,
            save,
            selected_file_index,
            hex_buffer,
            icon_viewer,
        });
        Ok(())
    }

    fn select_editor_file(&mut self, index: usize) {
        if let Some(editor) = self.save_editor.as_mut()
            && let Some((_, bytes)) = editor.save.files.get(index)
        {
            editor.selected_file_index = Some(index);
            editor.hex_buffer = format_hex(bytes);
        }
    }

    fn single_selected_row(&self) -> Option<usize> {
        (self.selected_rows.len() == 1)
            .then(|| self.selected_rows.iter().next().copied())
            .flatten()
    }

    fn export_selected_internal_file(&mut self) -> Result<()> {
        let editor = self
            .save_editor
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no save is loaded in the editor"))?;
        let file_index = editor
            .selected_file_index
            .ok_or_else(|| anyhow::anyhow!("no file is selected"))?;
        let (entry, bytes) = &editor.save.files[file_index];

        let Some(path) = FileDialog::new().set_file_name(&entry.name).save_file() else {
            return Ok(());
        };
        fs::write(&path, bytes)?;
        self.status = format!("Exported {}", path.display());
        Ok(())
    }

    fn replace_selected_internal_file_from_disk(&mut self) -> Result<()> {
        let Some(path) = FileDialog::new().pick_file() else {
            return Ok(());
        };
        let data = fs::read(&path)?;

        let editor = self
            .save_editor
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("no save is loaded in the editor"))?;
        let file_index = editor
            .selected_file_index
            .ok_or_else(|| anyhow::anyhow!("no file is selected"))?;
        let (entry, bytes) = &mut editor.save.files[file_index];
        *bytes = data;
        entry.length = bytes.len() as u32;
        entry.modified = Tod::now_jst();
        editor.save.dirent.modified = entry.modified;
        editor.hex_buffer = format_hex(bytes);
        self.status = format!("Loaded replacement data from {}", path.display());
        Ok(())
    }

    fn apply_editor_hex(&mut self) -> Result<()> {
        let editor = self
            .save_editor
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("no save is loaded in the editor"))?;
        let file_index = editor
            .selected_file_index
            .ok_or_else(|| anyhow::anyhow!("no file is selected"))?;
        let parsed = parse_hex(&editor.hex_buffer)?;
        let (entry, bytes) = &mut editor.save.files[file_index];
        *bytes = parsed;
        entry.length = bytes.len() as u32;
        entry.modified = Tod::now_jst();
        editor.save.dirent.modified = entry.modified;
        editor.hex_buffer = format_hex(bytes);
        self.status = format!("Updated {} in memory", entry.name);
        Ok(())
    }

    fn save_editor_to_card(&mut self) -> Result<()> {
        self.apply_editor_hex()?;

        let (root_index, file_name, save) = {
            let editor = self
                .save_editor
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no save is loaded in the editor"))?;
            (
                editor.root_index,
                editor
                    .selected_file_index
                    .and_then(|index| editor.save.files.get(index))
                    .map(|(entry, _)| entry.name.clone()),
                editor.save.clone(),
            )
        };

        let Some(card) = self.card.as_mut() else {
            return Ok(());
        };
        card.replace_save(root_index, save)?;
        self.reload_saves()?;
        self.load_editor(root_index, file_name.as_deref())?;
        self.status = "Saved in-card file changes".to_string();
        Ok(())
    }

    fn reload_editor_from_card(&mut self) -> Result<()> {
        let (root_index, file_name) = {
            let editor = self
                .save_editor
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no save is loaded in the editor"))?;
            (
                editor.root_index,
                editor
                    .selected_file_index
                    .and_then(|index| editor.save.files.get(index))
                    .map(|(entry, _)| entry.name.clone()),
            )
        };
        self.load_editor(root_index, file_name.as_deref())?;
        self.status = "Reloaded save data from card".to_string();
        Ok(())
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            let message = if self.status.is_empty() {
                if let Some(card) = &self.card {
                    format!(
                        "Loaded {} save(s) from {}",
                        self.saves.len(),
                        card.path().display()
                    )
                } else {
                    "Open a `.ps2` memory card image to begin.".to_string()
                }
            } else {
                self.status.clone()
            };
            ui.add_sized([ui.available_width(), 0.0], Label::new(message).truncate());
        });
    }

    fn error_window(&mut self, ctx: &egui::Context) {
        let Some(message) = self.error.clone() else {
            return;
        };

        let mut close = false;
        egui::Window::new("Error")
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .id_salt("error-scroll")
                    .show(ui, |ui| {
                        ui.add_sized([ui.available_width(), 0.0], Label::new(message).wrap());
                    });
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        if close {
            self.error = None;
        }
    }

    fn delete_confirmation(&mut self, ctx: &egui::Context) {
        if !self.confirm_delete {
            return;
        }

        let names = self
            .selected_rows
            .iter()
            .filter_map(|row| self.saves.get(*row).map(|save| save.dirname.clone()))
            .collect::<Vec<_>>()
            .join(", ");

        egui::Window::new("Delete Saves")
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_sized(
                    [ui.available_width(), 0.0],
                    Label::new(format!("Delete {}?", names)).wrap(),
                );
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.confirm_delete = false;
                    }
                    if ui.button("Delete").clicked() {
                        self.confirm_delete = false;
                        self.run_action(|app| app.delete_selected());
                    }
                });
            });
    }

    fn open_card_dialog(&mut self) {
        let Some(path) = FileDialog::new()
            .add_filter("PS2 memory cards", &["ps2"])
            .pick_file()
        else {
            return;
        };

        self.run_action(|app| app.open_card(path));
    }

    fn open_card(&mut self, path: PathBuf) -> Result<()> {
        let card = MemoryCardImage::open(&path)?;
        self.card = Some(card);
        self.selected_rows.clear();
        self.save_editor = None;
        self.reload_saves()?;
        self.status = format!("Opened {}", path.display());
        Ok(())
    }

    fn reload_saves(&mut self) -> Result<()> {
        let Some(card) = &self.card else {
            return Ok(());
        };

        self.saves = card.list_saves()?;
        self.selected_rows.retain(|row| *row < self.saves.len());
        Ok(())
    }

    fn import_saves(&mut self) -> Result<()> {
        let Some(paths) = FileDialog::new()
            .add_filter("PS2 saves", &["psu", "cbs", "sps", "xps", "max"])
            .pick_files()
        else {
            return Ok(());
        };

        let Some(card) = self.card.as_mut() else {
            return Ok(());
        };

        let mut imported = 0_usize;
        let mut failures = Vec::new();
        for path in paths {
            match crate::save::SaveFile::from_path(&path).and_then(|save| card.import_save(save)) {
                Ok(()) => imported += 1,
                Err(error) => failures.push(format!("{}: {error}", path.display())),
            }
        }

        self.reload_saves()?;
        self.status = format!("Imported {} save file(s)", imported);
        if !failures.is_empty() {
            self.error = Some(failures.join("\n"));
        }
        Ok(())
    }

    fn export_saves(&mut self) -> Result<()> {
        let Some(card) = &self.card else {
            return Ok(());
        };

        let selected = self.selected_root_indices();
        if selected.is_empty() {
            return Ok(());
        }

        if selected.len() == 1 {
            let save = card.export_save(selected[0])?;
            let suggested = format!("{}.psu", save.export_basename());
            let Some(path) = FileDialog::new()
                .add_filter("EMS/PSU", &["psu"])
                .add_filter("MAX Drive", &["max"])
                .set_file_name(&suggested)
                .save_file()
            else {
                return Ok(());
            };
            let bytes = match path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.to_ascii_lowercase())
                .as_deref()
            {
                Some("max") => save.save_max()?,
                _ => save.save_psu()?,
            };
            std::fs::write(&path, bytes)?;
            self.status = format!("Exported {}", path.display());
            return Ok(());
        }

        let Some(folder) = FileDialog::new().pick_folder() else {
            return Ok(());
        };

        for root_index in selected {
            let save = card.export_save(root_index)?;
            let filename = format!("{}.psu", save.export_basename());
            std::fs::write(folder.join(filename), save.save_psu()?)?;
        }
        self.status = format!("Exported {} saves", self.selected_rows.len());
        Ok(())
    }

    fn delete_selected(&mut self) -> Result<()> {
        let selected = self.selected_root_indices();
        let Some(card) = self.card.as_mut() else {
            return Ok(());
        };

        for root_index in selected {
            card.delete_save(root_index)?;
        }
        self.selected_rows.clear();
        self.save_editor = None;
        self.reload_saves()?;
        self.status = "Deleted selected saves".to_string();
        Ok(())
    }

    fn selected_root_indices(&self) -> Vec<usize> {
        self.selected_rows
            .iter()
            .filter_map(|row| self.saves.get(*row).map(|save| save.root_index))
            .collect()
    }

    fn run_action(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(error) = f(self) {
            self.error = Some(error.to_string());
        }
    }
}

fn configure_egui(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, font) in load_cjk_fallback_fonts() {
        fonts.font_data.insert(name.clone().into(), font.into());
        if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            family.push(name.clone().into());
        }
        if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
            family.push(name.into());
        }
    }
    ctx.set_fonts(fonts);
}

fn load_cjk_fallback_fonts() -> Vec<(String, FontData)> {
    let mut fonts = Vec::new();

    if let Ok(home) = std::env::var("HOME") {
        let path = Path::new(&home).join("Library/Fonts/NotoSansSC-VariableFont_wght.ttf");
        if let Some(font) = read_font(&path, 0) {
            fonts.push(("noto_sans_sc".to_string(), font));
        }
    }

    for (name, path, index) in [
        (
            "stheiti_light",
            PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc"),
            0,
        ),
        (
            "songti",
            PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
            0,
        ),
        (
            "aquakana",
            PathBuf::from("/System/Library/Fonts/AquaKana.ttc"),
            0,
        ),
        (
            "cjk_symbols_fallback",
            PathBuf::from("/System/Library/Fonts/CJKSymbolsFallback.ttc"),
            0,
        ),
    ] {
        if let Some(font) = read_font(&path, index) {
            fonts.push((name.to_string(), font));
        }
    }

    fonts
}

fn read_font(path: &Path, index: u32) -> Option<FontData> {
    let bytes = fs::read(path).ok()?;
    let mut font = FontData::from_owned(bytes);
    font.index = index;
    Some(font)
}

fn detail_line(ui: &mut egui::Ui, label: &str, value: &str, wrap: bool) {
    ui.label(RichText::new(label).strong());
    let widget = if wrap {
        Label::new(value).wrap()
    } else {
        Label::new(value).truncate()
    };
    ui.add_sized([ui.available_width(), 0.0], widget);
    ui.add_space(4.0);
}

fn save_title(save: &SaveSummary) -> String {
    format!("{} {}", save.title_line1, save.title_line2)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_icon_viewer(save: &SaveFile) -> IconViewerState {
    match SaveIconPreview::from_save(save) {
        Ok(preview) => IconViewerState {
            preview,
            texture: None,
            error: None,
            auto_rotate: true,
            yaw: 0.45,
            pitch: 0.3,
        },
        Err(error) => IconViewerState {
            preview: None,
            texture: None,
            error: Some(error.to_string()),
            auto_rotate: false,
            yaw: 0.45,
            pitch: 0.3,
        },
    }
}

fn show_icon_metadata(ui: &mut egui::Ui, editor: &mut SaveEditorState) {
    if let Some(error) = &editor.icon_viewer.error {
        detail_line(ui, "Icon", &format!("Unavailable: {error}"), true);
        return;
    }

    let Some(preview) = editor.icon_viewer.preview.as_ref() else {
        detail_line(
            ui,
            "Icon",
            "This save does not contain a previewable PS2 icon.",
            true,
        );
        return;
    };

    let active_icon_name = preview.active_icon_name.clone();
    let view_icon_name = preview.view_icon_name.clone();
    let copy_icon_name = preview.copy_icon_name.clone();
    let delete_icon_name = preview.delete_icon_name.clone();

    detail_line(ui, "Icon", &active_icon_name, true);
    if !view_icon_name.is_empty() {
        detail_line(ui, "View Icon", &view_icon_name, false);
    }
    if !copy_icon_name.is_empty() {
        detail_line(ui, "Copy Icon", &copy_icon_name, false);
    }
    if !delete_icon_name.is_empty() {
        detail_line(ui, "Delete Icon", &delete_icon_name, false);
    }

    ui.label(RichText::new("Icon Preview").strong());
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut editor.icon_viewer.auto_rotate, "Auto rotate");
        if ui.button("Reset View").clicked() {
            editor.icon_viewer.yaw = 0.45;
            editor.icon_viewer.pitch = 0.3;
        }
    });

    if editor.icon_viewer.texture.is_none() {
        let texture_name = format!("save-icon-{}-{}", editor.root_index, active_icon_name);
        editor.icon_viewer.texture = Some(ui.ctx().load_texture(
            texture_name,
            preview.texture_image().clone(),
            egui::TextureOptions::LINEAR,
        ));
    }

    if editor.icon_viewer.auto_rotate {
        editor.icon_viewer.yaw += ui.input(|input| input.stable_dt) * 0.8;
        ui.ctx().request_repaint();
    }

    let viewer_size = ui.available_width().min(220.0).max(140.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(viewer_size, viewer_size), Sense::drag());
    if response.dragged() {
        let delta = ui.input(|input| input.pointer.delta());
        editor.icon_viewer.yaw += delta.x * 0.01;
        editor.icon_viewer.pitch = (editor.icon_viewer.pitch - delta.y * 0.01).clamp(-1.2, 1.2);
        ui.ctx().request_repaint();
    }

    if let Some(texture) = &editor.icon_viewer.texture {
        preview.paint(
            &ui.painter_at(rect),
            rect,
            texture.id(),
            editor.icon_viewer.yaw,
            editor.icon_viewer.pitch,
        );
    }

    ui.add_sized(
        [ui.available_width(), 0.0],
        Label::new("Drag inside the preview to rotate the save icon.").wrap(),
    );
    ui.add_space(4.0);
}

fn format_hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (line_index, chunk) in bytes.chunks(16).enumerate() {
        if line_index != 0 {
            out.push('\n');
        }
        for (index, byte) in chunk.iter().enumerate() {
            if index != 0 {
                out.push(' ');
            }
            out.push_str(&format!("{:02X}", byte));
        }
    }
    out
}

fn parse_hex(text: &str) -> Result<Vec<u8>> {
    let digits = text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>();
    if digits.is_empty() {
        return Ok(Vec::new());
    }
    if digits.len() % 2 != 0 {
        anyhow::bail!("hex input must contain an even number of digits");
    }

    let mut out = Vec::with_capacity(digits.len() / 2);
    let bytes = digits.as_bytes();
    for index in (0..bytes.len()).step_by(2) {
        let hex = std::str::from_utf8(&bytes[index..index + 2])?;
        out.push(u8::from_str_radix(hex, 16)?);
    }
    Ok(out)
}

fn ascii_preview(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(32).take(12) {
        if !out.is_empty() {
            out.push('\n');
        }
        for &byte in chunk {
            let ch = if byte.is_ascii_graphic() || byte == b' ' {
                byte as char
            } else {
                '.'
            };
            out.push(ch);
        }
    }
    out
}
