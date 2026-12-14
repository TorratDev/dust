use super::{savestate_editor, window::Window};
use crate::{
    config::Config,
    emu::ds_slot_rom::DsSlotRom,
    utils::icon_data_to_rgba8,
};
use chrono::{DateTime, Local, TimeZone};
use dust_core::{
    ds_slot::rom::{icon_title, Contents},
    Model,
};
use imgui::{Condition, Image, Key, StyleColor, StyleVar, TextureId, Ui, WindowFlags};
use std::path::PathBuf;

pub enum StartHubAction {
    LaunchRom(PathBuf),
    ResumeSavestate {
        rom_path: PathBuf,
        savestate_name: String,
    },
    OpenRomDialog,
    BootFirmware,
    OpenSettings,
    RemoveRecent(PathBuf),
    ClearRecents,
}

struct CachedGame {
    path: PathBuf,
    console: emu_api::ConsoleKind,
    title: String,
    subtitle: Option<String>,
    last_played_unix: i64,
    exists: bool,
    icon_texture: Option<TextureId>,
    savestate_count: usize,
    latest_savestate_name: Option<String>,
    latest_savestate_path: Option<PathBuf>,
}

pub struct StartHub {
    entries: Vec<CachedGame>,
    hero_preview_texture: Option<TextureId>,
    dirty: bool,
    selected_index: usize,
    hovered_file_active: bool,
    context_menu_index: Option<usize>,
}

impl StartHub {
    pub fn new() -> Self {
        StartHub {
            entries: Vec::new(),
            hero_preview_texture: None,
            dirty: true,
            selected_index: 0,
            hovered_file_active: false,
            context_menu_index: None,
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn set_hovered_file(&mut self, hovered: bool) {
        self.hovered_file_active = hovered;
    }

    pub fn cleanup(&mut self, window: &Window) {
        for entry in self.entries.drain(..) {
            if let Some(tex) = entry.icon_texture {
                window.imgui_gfx.remove_texture(tex);
            }
        }
        if let Some(tex) = self.hero_preview_texture.take() {
            window.imgui_gfx.remove_texture(tex);
        }
    }

    fn refresh(&mut self, window: &Window, config: &Config) {
        self.cleanup(window);
        self.dirty = false;

        let savestate_dir = config!(config, &savestate_dir_path).0.clone();

        for recent in &config.recent_games {
            let path = recent.path.0.clone();
            let exists = path.is_file();
            let file_stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown")
                .to_owned();

            let console =
                emu_api::ConsoleKind::detect_from_path(&path).unwrap_or(emu_api::ConsoleKind::Ds);
            let mut title = file_stem.clone();
            let mut subtitle = None;
            let mut icon_texture = None;

            if exists {
                match console {
                    emu_api::ConsoleKind::Ds => {
                        if let Ok(rom) = DsSlotRom::new(&path, 0, Model::Ds) {
                            if let Some(offset) = icon_title::read_icon_title_offset(&rom) {
                                if offset != 0 && (offset as u64) + 0x240 <= rom.len() {
                                    if let Some(icon) =
                                        icon_title::DefaultIcon::decode_at_offset(offset, &rom)
                                    {
                                        let rgba = icon_data_to_rgba8(&icon.palette, &icon.pixels);
                                        icon_texture =
                                            Some(create_icon_texture(window, 32, 32, &rgba[..]));
                                    }
                                    if let Ok(ver) =
                                        icon_title::VersionCrcData::decode_at_offset(offset, &rom)
                                    {
                                        if let Some(titles) = icon_title::Titles::decode_at_offset(
                                            offset,
                                            ver.version,
                                            &rom,
                                        ) {
                                            let raw = titles
                                                .english
                                                .as_deref()
                                                .ok()
                                                .or_else(|| titles.japanese.as_deref().ok());
                                            if let Some(raw) = raw {
                                                let (parsed_title, parsed_sub) =
                                                    parse_banner_title(raw);
                                                if !parsed_title.is_empty() {
                                                    title = parsed_title;
                                                    subtitle = parsed_sub;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    emu_api::ConsoleKind::Ctr | emu_api::ConsoleKind::Nx => {
                        if let Some(meta) = emu_api::parse_rom_metadata(&path) {
                            if !meta.title.is_empty() {
                                title = meta.title;
                            }
                            subtitle = meta.subtitle;
                            if let Some(icon) = meta.icon {
                                icon_texture = Some(create_icon_texture(
                                    window,
                                    icon.width,
                                    icon.height,
                                    &icon.pixels,
                                ));
                            }
                        }
                    }
                }
            }

            let (savestate_count, latest_savestate) =
                savestate_editor::scan_game_savestates(&savestate_dir, &file_stem);
            let (latest_savestate_name, latest_savestate_path) = match latest_savestate {
                Some((name, state_path)) => (Some(name), Some(state_path)),
                None => (None, None),
            };

            self.entries.push(CachedGame {
                path,
                console,
                title,
                subtitle,
                last_played_unix: recent.last_played_unix,
                exists,
                icon_texture,
                savestate_count,
                latest_savestate_name,
                latest_savestate_path,
            });
        }

        if let Some(hero) = self.entries.first() {
            if let Some(state_path) = &hero.latest_savestate_path {
                self.hero_preview_texture =
                    savestate_editor::load_preview_texture(state_path, window);
            }
        }

        if self.entries.is_empty() {
            self.selected_index = 0;
        } else {
            self.selected_index = self.selected_index.min(self.entries.len() - 1);
        }
    }

    pub fn draw(
        &mut self,
        ui: &Ui,
        window: &Window,
        config: &Config,
        game_db_available: bool,
        keyboard_nav_enabled: bool,
        menu_bar_visible: bool,
    ) -> Option<StartHubAction> {
        if self.dirty {
            self.refresh(window, config);
        }

        let mut action = None;
        let window_size = window.inner_size();
        let menu_bar_height = if menu_bar_visible {
            ui.frame_height()
        } else {
            0.0
        };
        let hub_win_size = [
            window_size.width as f32,
            (window_size.height as f32 - menu_bar_height).max(1.0),
        ];

        const BG_COLOR: [f32; 4] = [0.086, 0.094, 0.114, 1.0];
        const CARD_COLOR: [f32; 4] = [0.125, 0.141, 0.173, 1.0];
        const CARD_HOVER: [f32; 4] = [0.165, 0.188, 0.231, 1.0];
        const PILL_COLOR: [f32; 4] = [0.145, 0.165, 0.204, 1.0];
        const ACCENT: [f32; 4] = [0.22, 0.74, 0.97, 1.0];
        const ACCENT_HOVER: [f32; 4] = [0.32, 0.80, 0.99, 1.0];
        const ACCENT_ACTIVE: [f32; 4] = [0.15, 0.63, 0.86, 1.0];
        const TEXT_MUTED: [f32; 4] = [0.60, 0.65, 0.73, 1.0];
        const GREEN: [f32; 4] = [0.29, 0.87, 0.50, 1.0];
        const AMBER: [f32; 4] = [0.98, 0.75, 0.14, 1.0];
        const BORDER_SUBTLE: [f32; 4] = [0.22, 0.25, 0.31, 1.0];

        let _win_bg = ui.push_style_color(StyleColor::WindowBg, BG_COLOR);
        let _win_pad = ui.push_style_var(StyleVar::WindowPadding([24.0, 20.0]));
        let _win_round = ui.push_style_var(StyleVar::WindowRounding(0.0));

        ui.window("##start_hub")
            .position([0.0, menu_bar_height], Condition::Always)
            .size(hub_win_size, Condition::Always)
            .flags(
                WindowFlags::NO_DECORATION
                    | WindowFlags::NO_MOVE
                    | WindowFlags::NO_RESIZE
                    | WindowFlags::NO_SAVED_SETTINGS
                    | WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS,
            )
            .build(|| {
                let avail_w = ui.content_region_avail()[0];
                let hub_width = (avail_w - 16.0).clamp(320.0, 900.0);
                let left_margin = ((avail_w - hub_width) * 0.5).max(0.0);
                let cols = if hub_width >= 720.0 {
                    3
                } else if hub_width >= 460.0 {
                    2
                } else {
                    1
                };

                if keyboard_nav_enabled && !self.entries.is_empty() {
                    let count = self.entries.len();
                    if ui.is_key_pressed(Key::DownArrow) {
                        self.selected_index = if self.selected_index == 0 {
                            (1).min(count - 1)
                        } else {
                            (self.selected_index + cols).min(count - 1)
                        };
                    } else if ui.is_key_pressed(Key::UpArrow) {
                        self.selected_index = self.selected_index.saturating_sub(cols);
                    } else if ui.is_key_pressed(Key::RightArrow) {
                        self.selected_index = (self.selected_index + 1).min(count - 1);
                    } else if ui.is_key_pressed(Key::LeftArrow) {
                        self.selected_index = self.selected_index.saturating_sub(1);
                    } else if ui.is_key_pressed(Key::Enter) || ui.is_key_pressed(Key::KeypadEnter)
                    {
                        if let Some(entry) = self.entries.get(self.selected_index) {
                            if entry.exists {
                                action = Some(StartHubAction::LaunchRom(entry.path.clone()));
                            }
                        }
                    }
                }

                let start_x = ui.cursor_pos()[0] + left_margin;
                let now_unix = chrono::Utc::now().timestamp();

                // Header
                ui.dummy([0.0, 4.0]);
                {
                    let _font = ui.push_font(window.imgui.title_font);
                    let title_w = ui.calc_text_size("DUST")[0];
                    ui.set_cursor_pos([start_x + (hub_width - title_w) * 0.5, ui.cursor_pos()[1]]);
                    ui.text("DUST");
                }
                {
                    let subtitle = "Nintendo DS Emulator";
                    let sub_w = ui.calc_text_size(subtitle)[0];
                    ui.set_cursor_pos([start_x + (hub_width - sub_w) * 0.5, ui.cursor_pos()[1]]);
                    ui.text_colored(TEXT_MUTED, subtitle);
                }

                ui.dummy([0.0, 6.0]);

                // Status pills
                {
                    let sys_paths = config!(config, &sys_paths);
                    let prefer_hle = config!(config, prefer_hle_bios);
                    let has_bios = sys_paths.arm7_bios.as_ref().is_some_and(|p| p.0.is_file())
                        && sys_paths.arm9_bios.as_ref().is_some_and(|p| p.0.is_file());
                    let has_fw = sys_paths.firmware.as_ref().is_some_and(|p| p.0.is_file());

                    let (bios_label, bios_color) = if !prefer_hle && has_bios {
                        ("\u{f111} BIOS: Ready", GREEN)
                    } else {
                        ("\u{f111} BIOS: HLE", ACCENT)
                    };
                    let (fw_label, fw_color) = if has_fw {
                        ("\u{f111} Firmware: Ready", GREEN)
                    } else {
                        ("\u{f111} Firmware: Built-in", TEXT_MUTED)
                    };
                    let (db_label, db_color) = if game_db_available {
                        ("\u{f111} Game DB: Loaded", GREEN)
                    } else {
                        ("\u{f111} Game DB: Missing", TEXT_MUTED)
                    };

                    let frame_pad_x = 12.0;
                    let spacing = 8.0;
                    let pill_w = |label: &str| ui.calc_text_size(label)[0] + frame_pad_x * 2.0;
                    let total_pills_w =
                        pill_w(bios_label) + pill_w(fw_label) + pill_w(db_label) + spacing * 2.0;
                    let pills_x = start_x + ((hub_width - total_pills_w) * 0.5).max(0.0);

                    let _pill_bg = ui.push_style_color(StyleColor::Button, PILL_COLOR);
                    let _pill_hover = ui.push_style_color(StyleColor::ButtonHovered, CARD_HOVER);
                    let _pill_active = ui.push_style_color(StyleColor::ButtonActive, CARD_HOVER);
                    let _pill_round = ui.push_style_var(StyleVar::FrameRounding(12.0));
                    let _pill_pad = ui.push_style_var(StyleVar::FramePadding([frame_pad_x, 4.0]));

                    ui.set_cursor_pos([pills_x, ui.cursor_pos()[1]]);
                    for (i, (label, color)) in [
                        (bios_label, bios_color),
                        (fw_label, fw_color),
                        (db_label, db_color),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if i > 0 {
                            ui.same_line_with_spacing(0.0, spacing);
                        }
                        let _txt = ui.push_style_color(StyleColor::Text, color);
                        if ui.button(label) {
                            action = Some(StartHubAction::OpenSettings);
                        }
                        if ui.is_item_hovered() {
                            ui.tooltip_text("Open Settings");
                        }
                    }
                }

                ui.dummy([0.0, 14.0]);

                // Hero Card: Continue Last Game
                if let Some(hero) = self.entries.first() {
                    ui.set_cursor_pos([start_x, ui.cursor_pos()[1]]);
                    ui.text_colored(TEXT_MUTED, "CONTINUE LAST GAME");
                    ui.dummy([0.0, 4.0]);

                    let hero_selected = self.selected_index == 0;
                    let _card_bg = ui.push_style_color(StyleColor::ChildBg, CARD_COLOR);
                    let _card_border = ui.push_style_color(
                        StyleColor::Border,
                        if hero_selected { ACCENT } else { BORDER_SUBTLE },
                    );
                    let _card_round = ui.push_style_var(StyleVar::ChildRounding(8.0));
                    let _card_bsize = ui.push_style_var(StyleVar::ChildBorderSize(
                        if hero_selected { 1.5 } else { 1.0 },
                    ));
                    let _card_pad = ui.push_style_var(StyleVar::WindowPadding([16.0, 14.0]));

                    ui.set_cursor_pos([start_x, ui.cursor_pos()[1]]);
                    let mut hero_right_clicked = false;
                    ui.child_window("##hero_card")
                        .size([hub_width, 108.0])
                        .border(true)
                        .build(|| {
                            let inner_h = ui.content_region_avail()[1];
                            let icon_size = 64.0;
                            let icon_y = ui.cursor_pos()[1] + ((inner_h - icon_size) * 0.5).max(0.0);
                            ui.set_cursor_pos([ui.cursor_pos()[0], icon_y]);
                            if let Some(tex) = hero.icon_texture {
                                Image::new(tex, [icon_size, icon_size]).build(ui);
                            } else {
                                draw_fallback_icon(ui, window, icon_size, TEXT_MUTED);
                            }

                            ui.same_line_with_spacing(0.0, 16.0);

                            let preview_w = if self.hero_preview_texture.is_some() {
                                52.0 + 14.0
                            } else {
                                0.0
                            };
                            let resume_btn_w = 124.0;
                            let right_block_w = preview_w + resume_btn_w + 12.0;

                            let text_x = ui.cursor_pos()[0];
                            let text_y = ui.cursor_pos()[1] + 6.0;
                            ui.set_cursor_pos([text_x, text_y]);
                            ui.group(|| {
                                {
                                    let _hfont = ui.push_font(window.imgui.heading_font);
                                    ui.text(&hero.title);
                                }
                                ui.same_line_with_spacing(0.0, 8.0);
                                draw_console_badge(ui, hero.console);
                                if let Some(sub) = &hero.subtitle {
                                    ui.text_colored(TEXT_MUTED, sub);
                                }
                                let rel = format_relative_time(hero.last_played_unix, now_unix);
                                if !hero.exists {
                                    ui.text_colored(AMBER, format!("{rel} · File not found"));
                                } else if hero.savestate_count > 0 {
                                    let state_label = match &hero.latest_savestate_name {
                                        Some(name) => format!(
                                            "{rel} · {} savestate{} ({name})",
                                            hero.savestate_count,
                                            if hero.savestate_count == 1 { "" } else { "s" }
                                        ),
                                        None => format!(
                                            "{rel} · {} savestate{}",
                                            hero.savestate_count,
                                            if hero.savestate_count == 1 { "" } else { "s" }
                                        ),
                                    };
                                    ui.text_colored(TEXT_MUTED, state_label);
                                } else {
                                    ui.text_colored(TEXT_MUTED, format!("Last played {rel}"));
                                }
                            });

                            let win_w = ui.window_size()[0];
                            let right_start_x = (win_w - 16.0 - right_block_w).max(text_x + 120.0);

                            if let Some(preview_tex) = self.hero_preview_texture {
                                let preview_h = 78.0;
                                let preview_w_img = 52.0;
                                let py = ui.window_content_region_min()[1]
                                    + ((inner_h - preview_h) * 0.5).max(0.0);
                                ui.set_cursor_pos([right_start_x, py]);
                                Image::new(preview_tex, [preview_w_img, preview_h]).build(ui);
                            }

                            let btn_h = 38.0;
                            let by = ui.window_content_region_min()[1]
                                + ((inner_h - btn_h) * 0.5).max(0.0);
                            ui.set_cursor_pos([right_start_x + preview_w, by]);
                            ui.enabled(hero.exists, || {
                                let _btn = ui.push_style_color(StyleColor::Button, ACCENT);
                                let _btn_h =
                                    ui.push_style_color(StyleColor::ButtonHovered, ACCENT_HOVER);
                                let _btn_a =
                                    ui.push_style_color(StyleColor::ButtonActive, ACCENT_ACTIVE);
                                let _btn_txt =
                                    ui.push_style_color(StyleColor::Text, [0.05, 0.08, 0.12, 1.0]);
                                let _round = ui.push_style_var(StyleVar::FrameRounding(6.0));
                                if ui.button_with_size("\u{f04b}  Resume", [resume_btn_w, btn_h]) {
                                    action = Some(StartHubAction::LaunchRom(hero.path.clone()));
                                }
                            });

                            if ui.is_window_hovered()
                                && ui.is_mouse_clicked(imgui::MouseButton::Right)
                            {
                                hero_right_clicked = true;
                            }
                        });

                    if hero_right_clicked {
                        self.selected_index = 0;
                        self.context_menu_index = Some(0);
                        ui.open_popup("##recent_ctx");
                    }

                    ui.dummy([0.0, 14.0]);
                }

                // Recent Games Grid or Empty State
                if self.entries.len() > 1 {
                    ui.set_cursor_pos([start_x, ui.cursor_pos()[1]]);
                    ui.text_colored(TEXT_MUTED, "RECENT GAMES");
                    {
                        let clear_w = 56.0;
                        ui.same_line();
                        ui.set_cursor_pos([
                            start_x + hub_width - clear_w,
                            ui.cursor_pos()[1] - 2.0,
                        ]);
                        let _bg = ui.push_style_color(StyleColor::Button, [0.0, 0.0, 0.0, 0.0]);
                        let _bgh = ui.push_style_color(StyleColor::ButtonHovered, CARD_HOVER);
                        let _txt = ui.push_style_color(StyleColor::Text, TEXT_MUTED);
                        if ui.button_with_size("Clear", [clear_w, 0.0]) {
                            action = Some(StartHubAction::ClearRecents);
                        }
                    }
                    ui.dummy([0.0, 4.0]);

                    let card_spacing = 10.0;
                    let card_w = ((hub_width - card_spacing * (cols - 1) as f32) / cols as f32)
                        .floor()
                        .max(120.0);
                    let card_h = 62.0;

                    for (grid_i, entry) in self.entries[1..].iter().enumerate() {
                        let entry_idx = grid_i + 1;
                        let col = grid_i % cols;
                        if col == 0 {
                            ui.set_cursor_pos([start_x, ui.cursor_pos()[1]]);
                        } else {
                            ui.same_line_with_spacing(0.0, card_spacing);
                        }

                        let is_selected = self.selected_index == entry_idx;
                        let _card_bg = ui.push_style_color(StyleColor::ChildBg, CARD_COLOR);
                        let _card_border = ui.push_style_color(
                            StyleColor::Border,
                            if is_selected { ACCENT } else { BORDER_SUBTLE },
                        );
                        let _card_round = ui.push_style_var(StyleVar::ChildRounding(6.0));
                        let _card_bsize = ui.push_style_var(StyleVar::ChildBorderSize(
                            if is_selected { 1.5 } else { 1.0 },
                        ));
                        let _card_pad = ui.push_style_var(StyleVar::WindowPadding([10.0, 10.0]));

                        let id = format!("##recent_{entry_idx}");
                        let mut clicked = false;
                        let mut right_clicked = false;
                        ui.child_window(&id)
                            .size([card_w, card_h])
                            .border(true)
                            .flags(
                                WindowFlags::NO_SCROLLBAR | WindowFlags::NO_SCROLL_WITH_MOUSE,
                            )
                            .build(|| {
                                let icon_size = 38.0;
                                if let Some(tex) = entry.icon_texture {
                                    Image::new(tex, [icon_size, icon_size]).build(ui);
                                } else {
                                    draw_fallback_icon(ui, window, icon_size, TEXT_MUTED);
                                }
                                ui.same_line_with_spacing(0.0, 10.0);
                                ui.group(|| {
                                    ui.text(&entry.title);
                                    let rel =
                                        format_relative_time(entry.last_played_unix, now_unix);
                                    draw_console_badge(ui, entry.console);
                                    ui.same_line_with_spacing(0.0, 6.0);
                                    if !entry.exists {
                                        ui.text_colored(AMBER, "Missing");
                                    } else {
                                        ui.text_colored(TEXT_MUTED, rel);
                                    }
                                });

                                if ui.is_window_hovered() {
                                    if ui.is_mouse_clicked(imgui::MouseButton::Left) {
                                        clicked = true;
                                    }
                                    if ui.is_mouse_clicked(imgui::MouseButton::Right) {
                                        right_clicked = true;
                                    }
                                }
                            });

                        if clicked {
                            self.selected_index = entry_idx;
                            if entry.exists {
                                action = Some(StartHubAction::LaunchRom(entry.path.clone()));
                            }
                        }
                        if right_clicked {
                            self.selected_index = entry_idx;
                            self.context_menu_index = Some(entry_idx);
                            ui.open_popup("##recent_ctx");
                        }
                    }

                    ui.dummy([0.0, 16.0]);
                } else if self.entries.is_empty() {
                    let _card_bg = ui.push_style_color(StyleColor::ChildBg, CARD_COLOR);
                    let _card_border = ui.push_style_color(StyleColor::Border, BORDER_SUBTLE);
                    let _card_round = ui.push_style_var(StyleVar::ChildRounding(8.0));
                    let _card_bsize = ui.push_style_var(StyleVar::ChildBorderSize(1.0));

                    ui.set_cursor_pos([start_x, ui.cursor_pos()[1]]);
                    ui.child_window("##empty_state")
                        .size([hub_width, 92.0])
                        .border(true)
                        .build(|| {
                            let msg = "\u{f11b}  No recent games yet — open a ROM or drag & drop one here";
                            let msg_w = ui.calc_text_size(msg)[0];
                            let avail = ui.content_region_avail();
                            ui.set_cursor_pos([
                                ui.cursor_pos()[0] + ((avail[0] - msg_w) * 0.5).max(0.0),
                                ui.cursor_pos()[1] + ((avail[1] - ui.text_line_height()) * 0.5).max(0.0),
                            ]);
                            ui.text_colored(TEXT_MUTED, msg);
                        });
                    ui.dummy([0.0, 16.0]);
                }

                ui.popup("##recent_ctx", || {
                    if let Some(idx) = self.context_menu_index {
                        if let Some(entry) = self.entries.get(idx) {
                            if ui.menu_item_config("Play").enabled(entry.exists).build() {
                                action = Some(StartHubAction::LaunchRom(entry.path.clone()));
                            }
                            if let Some(name) = &entry.latest_savestate_name {
                                if ui
                                    .menu_item_config(format!("Load savestate ({name})"))
                                    .enabled(entry.exists)
                                    .build()
                                {
                                    action = Some(StartHubAction::ResumeSavestate {
                                        rom_path: entry.path.clone(),
                                        savestate_name: name.clone(),
                                    });
                                }
                            }
                            if ui.menu_item("Remove from recent") {
                                action = Some(StartHubAction::RemoveRecent(entry.path.clone()));
                            }
                        }
                    }
                });

                // Bottom Action Row
                {
                    let btn_w = 148.0;
                    let btn_h = 34.0;
                    let spacing = 12.0;
                    let total_w = btn_w * 3.0 + spacing * 2.0;
                    let btns_x = start_x + ((hub_width - total_w) * 0.5).max(0.0);

                    let _btn_bg = ui.push_style_color(StyleColor::Button, CARD_COLOR);
                    let _btn_hover = ui.push_style_color(StyleColor::ButtonHovered, CARD_HOVER);
                    let _btn_active = ui.push_style_color(StyleColor::ButtonActive, CARD_HOVER);
                    let _btn_round = ui.push_style_var(StyleVar::FrameRounding(6.0));

                    ui.set_cursor_pos([btns_x, ui.cursor_pos()[1]]);
                    if ui.button_with_size("\u{f07c}  Open ROM...", [btn_w, btn_h]) {
                        action = Some(StartHubAction::OpenRomDialog);
                    }
                    ui.same_line_with_spacing(0.0, spacing);
                    if ui.button_with_size("\u{f2db}  Boot Firmware", [btn_w, btn_h]) {
                        action = Some(StartHubAction::BootFirmware);
                    }
                    ui.same_line_with_spacing(0.0, spacing);
                    if ui.button_with_size("\u{f013}  Settings", [btn_w, btn_h]) {
                        action = Some(StartHubAction::OpenSettings);
                    }
                }

                ui.dummy([0.0, 8.0]);
                {
                    let hint = "Drag & drop a ROM file anywhere to launch";
                    let hint_w = ui.calc_text_size(hint)[0];
                    ui.set_cursor_pos([start_x + (hub_width - hint_w) * 0.5, ui.cursor_pos()[1]]);
                    ui.text_colored(TEXT_MUTED, hint);
                }
            });

        // Drag-and-drop hover overlay
        if self.hovered_file_active {
            let draw_list = ui.get_foreground_draw_list();
            let full_w = window_size.width as f32;
            let full_h = window_size.height as f32;
            draw_list
                .add_rect([0.0, 0.0], [full_w, full_h], [0.059, 0.090, 0.165, 0.78])
                .filled(true)
                .build();
            draw_list
                .add_rect([24.0, 24.0], [full_w - 24.0, full_h - 24.0], ACCENT)
                .rounding(12.0)
                .thickness(2.5)
                .build();

            let _font = ui.push_font(window.imgui.title_font);
            let label = "\u{f07c}  Drop ROM to launch";
            let text_size = ui.calc_text_size(label);
            draw_list.add_text(
                [
                    (full_w - text_size[0]) * 0.5,
                    (full_h - text_size[1]) * 0.5,
                ],
                [1.0, 1.0, 1.0, 1.0],
                label,
            );
        }

        action
    }
}

fn draw_fallback_icon(ui: &Ui, window: &Window, size: f32, color: [f32; 4]) {
    let pos = ui.cursor_pos();
    ui.dummy([size, size]);
    let after = ui.cursor_pos();
    {
        let _font = ui.push_font(window.imgui.heading_font);
        let glyph = "\u{f11b}";
        let glyph_size = ui.calc_text_size(glyph);
        ui.set_cursor_pos([
            pos[0] + (size - glyph_size[0]) * 0.5,
            pos[1] + (size - glyph_size[1]) * 0.5,
        ]);
        ui.text_colored(color, glyph);
    }
    ui.set_cursor_pos(after);
}

fn console_badge_style(kind: emu_api::ConsoleKind) -> (&'static str, [f32; 4], [f32; 4]) {
    match kind {
        emu_api::ConsoleKind::Ds => (
            "DS",
            [0.14, 0.34, 0.52, 0.90],
            [0.45, 0.82, 0.99, 1.0],
        ),
        emu_api::ConsoleKind::Ctr => (
            "3DS",
            [0.46, 0.16, 0.24, 0.90],
            [0.98, 0.56, 0.64, 1.0],
        ),
        emu_api::ConsoleKind::Nx => (
            "Switch",
            [0.48, 0.14, 0.14, 0.90],
            [0.99, 0.52, 0.48, 1.0],
        ),
    }
}

fn draw_console_badge(ui: &Ui, kind: emu_api::ConsoleKind) {
    let (label, bg, fg) = console_badge_style(kind);
    let _bg = ui.push_style_color(StyleColor::Button, bg);
    let _bgh = ui.push_style_color(StyleColor::ButtonHovered, bg);
    let _bga = ui.push_style_color(StyleColor::ButtonActive, bg);
    let _fg = ui.push_style_color(StyleColor::Text, fg);
    let _round = ui.push_style_var(StyleVar::FrameRounding(4.0));
    let _pad = ui.push_style_var(StyleVar::FramePadding([5.0, 1.0]));
    ui.small_button(label);
}

fn create_icon_texture(
    window: &Window,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> TextureId {
    let texture = window.imgui_gfx.create_owned_texture(
        Some("StartHub ROM icon".into()),
        imgui_wgpu::TextureDescriptor {
            width,
            height,
            format: wgpu::TextureFormat::Rgba8Unorm,
            ..Default::default()
        },
        imgui_wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        },
    );
    texture.set_data(
        window.gfx_device(),
        window.gfx_queue(),
        rgba,
        Default::default(),
    );
    window
        .imgui_gfx
        .add_texture(imgui_wgpu::Texture::Owned(texture))
}

pub(crate) fn parse_banner_title(raw: &str) -> (String, Option<String>) {
    let mut lines = raw
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let Some(first) = lines.next() else {
        return (String::new(), None);
    };
    let rest: Vec<&str> = lines.collect();
    let subtitle = (!rest.is_empty()).then(|| rest.join(" · "));
    (first.to_owned(), subtitle)
}

pub(crate) fn format_relative_time(last_played_unix: i64, now_unix: i64) -> String {
    if last_played_unix <= 0 {
        return "Recently".to_owned();
    }
    let delta = now_unix.saturating_sub(last_played_unix);
    if delta < 60 {
        "Just now".to_owned()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else if delta < 172_800 {
        "Yesterday".to_owned()
    } else if delta < 604_800 {
        format!("{}d ago", delta / 86_400)
    } else {
        match Local.timestamp_opt(last_played_unix, 0).single() {
            Some(dt) => DateTime::<Local>::format(&dt, "%Y-%m-%d").to_string(),
            None => "Recently".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{format_relative_time, parse_banner_title};

    #[test]
    fn parse_banner_title_handles_multiline_single_and_empty() {
        assert_eq!(
            parse_banner_title("New Super Mario Bros.\nNintendo\nUSA"),
            (
                "New Super Mario Bros.".to_owned(),
                Some("Nintendo · USA".to_owned())
            )
        );
        assert_eq!(
            parse_banner_title("  Mario Kart DS  \n\n"),
            ("Mario Kart DS".to_owned(), None)
        );
        assert_eq!(parse_banner_title("\n  \n"), (String::new(), None));
    }

    #[test]
    fn format_relative_time_formats_buckets() {
        let now = 1_700_000_000;
        assert_eq!(format_relative_time(0, now), "Recently");
        assert_eq!(format_relative_time(now - 10, now), "Just now");
        assert_eq!(format_relative_time(now - 5 * 60, now), "5m ago");
        assert_eq!(format_relative_time(now - 3 * 3600, now), "3h ago");
        assert_eq!(format_relative_time(now - 90_000, now), "Yesterday");
        assert_eq!(format_relative_time(now - 4 * 86_400, now), "4d ago");
        let older = format_relative_time(now - 30 * 86_400, now);
        assert_eq!(older.len(), 10);
        assert!(older.contains('-'));
    }

    #[test]
    fn console_badge_labels_match_consoles() {
        assert_eq!(super::console_badge_style(emu_api::ConsoleKind::Ds).0, "DS");
        assert_eq!(super::console_badge_style(emu_api::ConsoleKind::Ctr).0, "3DS");
        assert_eq!(
            super::console_badge_style(emu_api::ConsoleKind::Nx).0,
            "Switch"
        );
    }
}
