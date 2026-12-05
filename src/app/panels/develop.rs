use eframe::egui::{
    self, Align, Align2, Color32, FontId, Key, Label, Layout, Rect, RichText, Sense, Vec2,
};

use crate::app::state::{AppState, RightTab, ToastKind, ViewMode, select_and_load};
use crate::app::worker::{Job, Worker};
use crate::models::EditParams;

use super::widgets::{
    ACCENT, DANGER, MUTED, VIEWPORT_BG, draw_histogram, format_exif, reveal_path,
};

pub fn central(ui: &mut egui::Ui, state: &mut AppState, worker: &Worker) {
    let Some(index) = state.current else {
        empty_develop(ui, state);
        return;
    };
    let Some(entry) = state.entries.get(index) else {
        empty_develop(ui, state);
        return;
    };
    let name = entry.item.file_name.clone();
    let exif = entry.item.exif.clone();
    let path = entry.item.path.clone();
    let status = entry.status.clone();
    let count = state.entries.len();
    let current_number = index + 1;

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui
            .small_button("‹")
            .on_hover_text(crate::i18n::tr("Previous (←)"))
            .clicked()
        {
            step(state, worker, -1);
        }
        if ui
            .small_button("›")
            .on_hover_text(crate::i18n::tr("Next (→)"))
            .clicked()
        {
            step(state, worker, 1);
        }
        ui.label(
            RichText::new(format!("{current_number}/{count}"))
                .small()
                .color(MUTED),
        );
        ui.add(Label::new(RichText::new(&name).strong()).truncate());
        ui.label(RichText::new(format_exif(&exif)).small().color(MUTED));

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let split = state.split_view;
            if ui
                .selectable_label(split, crate::i18n::tr("Split"))
                .on_hover_text(crate::i18n::tr("Split Before / After comparison"))
                .clicked()
            {
                state.split_view = !split;
                if state.split_view {
                    state.show_before = false;
                    if state.split_pos <= 0.01 {
                        state.split_pos = 0.5;
                    }
                }
            }
            let show_before = state.show_before;
            if ui
                .selectable_label(show_before, crate::i18n::tr("Before"))
                .on_hover_text(crate::i18n::tr(
                    "Toggle Before view (B) — hold Space to peek",
                ))
                .clicked()
            {
                state.show_before = !show_before;
                if state.show_before {
                    state.split_view = false;
                }
            }
            if ui
                .button("100%")
                .on_hover_text(crate::i18n::tr("Actual size (1)"))
                .clicked()
            {
                state.viewport.request_actual = true;
            }
            if ui
                .button(crate::i18n::tr("Fit"))
                .on_hover_text(crate::i18n::tr("Fit to view (F)"))
                .clicked()
            {
                state.viewport.zoom = 1.0;
                state.viewport.pan = Vec2::ZERO;
                state.viewport.request_actual = false;
            }
            if let Some(status) = &status
                && status.is_unsupported()
            {
                ui.label(
                    RichText::new(crate::i18n::tr("UNSUPPORTED"))
                        .small()
                        .color(DANGER),
                );
            } else if state.show_before {
                ui.label(
                    RichText::new(crate::i18n::tr("BEFORE"))
                        .small()
                        .color(ACCENT),
                );
            }
        });
    });
    ui.separator();

    let show_filmstrip = state.entries.len() > 1;
    let strip_height = if show_filmstrip { 70.0 } else { 0.0 };
    let available = Vec2::new(
        ui.available_width(),
        (ui.available_height() - strip_height).max(120.0),
    );
    let (rect, response) = ui.allocate_exact_size(available, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, VIEWPORT_BG);

    if status
        .as_ref()
        .is_some_and(crate::raw_engine::decoder::DecodeStatus::is_unsupported)
    {
        let reason = status
            .as_ref()
            .map(super::unsupported_reason)
            .unwrap_or_default();
        centered_message(
            ui,
            rect,
            crate::i18n::tr("This RAW file cannot be decoded"),
            &reason,
            DANGER,
        );
        let button_rect =
            Rect::from_center_size(rect.center() + Vec2::new(0.0, 78.0), Vec2::new(140.0, 28.0));
        if ui
            .put(
                button_rect,
                egui::Button::new(super::widgets::reveal_label()),
            )
            .clicked()
        {
            reveal_path(&path);
        }
        return;
    }

    let space_down = ui.input(|input| input.key_down(Key::Space));
    let show_before = state.show_before || space_down;
    let split_active =
        state.split_view && !show_before && state.before.is_some() && state.after.is_some();
    if state.split_pos <= 0.01 {
        state.split_pos = 0.5;
    }
    let split_x = rect.left() + rect.width() * state.split_pos.clamp(0.05, 0.95);
    let dragging_split = split_active
        && response.dragged()
        && response
            .interact_pointer_pos()
            .is_some_and(|pos| (pos.x - split_x).abs() < 36.0);

    let texture = if show_before {
        state.before.clone()
    } else {
        state.after.clone()
    }
    .or_else(|| state.after.clone());

    if response.double_clicked() {
        state.viewport.reset();
    }
    if dragging_split {
        if let Some(pos) = response.interact_pointer_pos() {
            state.split_pos = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.05, 0.95);
        }
    } else if response.dragged() {
        state.viewport.pan += response.drag_delta();
    }

    if let Some(texture) = texture {
        let image_size = texture.size_vec2();
        let fit = (rect.width() / image_size.x).min(rect.height() / image_size.y);
        state.viewport.fit = fit;
        if state.viewport.request_actual {
            state.viewport.zoom = (1.0 / fit).clamp(0.1, 16.0);
            state.viewport.request_actual = false;
        }
        if response.hovered() {
            let (scroll, zoom_delta) =
                ui.input(|input| (input.smooth_scroll_delta.y, input.zoom_delta()));
            let factor = if (zoom_delta - 1.0).abs() > 1e-4 {
                zoom_delta
            } else {
                (scroll * 0.0015).exp()
            };
            if (factor - 1.0).abs() > 1e-4 {
                state.viewport.zoom = (state.viewport.zoom * factor).clamp(0.1, 16.0);
            }
        }

        let scale = fit * state.viewport.zoom;
        let display = image_size * scale;
        let max_pan = (display * 0.5 + rect.size() * 0.5).max(rect.size());
        state.viewport.pan = state.viewport.pan.clamp(-max_pan, max_pan);
        let center = rect.center() + state.viewport.pan;
        let destination = Rect::from_center_size(center, display);
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(texture.id(), destination, uv, Color32::WHITE);

        if split_active && let Some(before_tex) = &state.before {
            let div_x = rect.left() + rect.width() * state.split_pos.clamp(0.05, 0.95);
            let left_clip = Rect::from_min_max(rect.min, egui::pos2(div_x, rect.max.y));
            ui.painter_at(left_clip)
                .image(before_tex.id(), destination, uv, Color32::WHITE);
            painter.line_segment(
                [
                    egui::pos2(div_x, rect.top()),
                    egui::pos2(div_x, rect.bottom()),
                ],
                egui::Stroke::new(1.5, Color32::from_white_alpha(220)),
            );
            painter.circle_filled(
                egui::pos2(div_x, rect.center().y),
                11.0,
                Color32::from_black_alpha(180),
            );
            painter.circle_stroke(
                egui::pos2(div_x, rect.center().y),
                11.0,
                egui::Stroke::new(1.5, Color32::WHITE),
            );
            painter.text(
                egui::pos2(div_x, rect.center().y),
                Align2::CENTER_CENTER,
                "<>",
                FontId::proportional(10.0),
                Color32::WHITE,
            );
            painter.text(
                rect.left_top() + Vec2::new(10.0, 8.0),
                Align2::LEFT_TOP,
                crate::i18n::tr("BEFORE"),
                FontId::proportional(12.0),
                Color32::from_white_alpha(210),
            );
        }

        if show_before {
            painter.text(
                rect.left_top() + Vec2::new(10.0, 8.0),
                Align2::LEFT_TOP,
                "BEFORE — release Space / click Before for After",
                FontId::proportional(13.0),
                Color32::WHITE,
            );
        }
        let zoom_percent = (state.viewport.zoom * fit * 100.0).round();
        painter.text(
            rect.right_bottom() + Vec2::new(-10.0, -8.0),
            Align2::RIGHT_BOTTOM,
            format!("{zoom_percent:.0}%"),
            FontId::proportional(12.0),
            Color32::from_gray(170),
        );
    } else if let Some(thumb) = state
        .entries
        .get(index)
        .and_then(|entry| entry.thumb.clone())
    {
        let image_size = thumb.size_vec2();
        let fit = (rect.width() / image_size.x)
            .min(rect.height() / image_size.y)
            .min(1.0);
        state.viewport.fit = fit;
        if state.viewport.request_actual {
            state.viewport.request_actual = false;
        }
        let display = image_size * fit;
        let destination = Rect::from_center_size(rect.center(), display);
        painter.image(
            thumb.id(),
            destination,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::from_gray(210),
        );
        loading_overlay(ui, rect, &state.status, !state.proxy_failed);
    } else {
        loading_overlay(ui, rect, &state.status, !state.proxy_failed);
        if !state.proxy_failed {
            let spinner_rect =
                Rect::from_center_size(rect.center() + Vec2::new(0.0, -36.0), Vec2::splat(22.0));
            ui.put(spinner_rect, egui::Spinner::new());
        }
    }

    if show_filmstrip {
        ui.separator();
        filmstrip(ui, state, worker, index);
    }
}

fn filmstrip(ui: &mut egui::Ui, state: &mut AppState, worker: &Worker, current: usize) {
    let mut clicked = None;
    let mut need_thumbs = Vec::new();
    egui::ScrollArea::horizontal()
        .id_salt("develop_filmstrip")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                for (i, entry) in state.entries.iter().enumerate() {
                    let size = Vec2::new(64.0, 48.0);
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    let painter = ui.painter_at(rect);
                    if let Some(thumb) = &entry.thumb {
                        painter.image(
                            thumb.id(),
                            rect,
                            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        super::widgets::thumb_placeholder(&painter, rect, "", MUTED);
                        if !entry.thumb_requested {
                            need_thumbs.push((i, entry.item.path.clone()));
                        }
                    }
                    let stroke = if i == current {
                        egui::Stroke::new(2.0, ACCENT)
                    } else {
                        egui::Stroke::new(1.0, Color32::from_gray(55))
                    };
                    painter.rect_stroke(rect, 3.0, stroke, egui::StrokeKind::Inside);
                    if response.on_hover_text(&entry.item.file_name).clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });

    for (i, path) in need_thumbs {
        if let Some(entry) = state.entries.get_mut(i) {
            entry.thumb_requested = true;
            worker.send(Job::LoadThumbnail {
                epoch: state.library_gen,
                index: i,
                path,
            });
        }
    }
    if let Some(target) = clicked
        && target != current
    {
        select_and_load(state, worker, target);
    }
}

fn empty_develop(ui: &mut egui::Ui, state: &mut AppState) {
    ui.vertical_centered(|ui| {
        ui.add_space(140.0);
        ui.label(
            RichText::new(crate::i18n::tr("No photo selected"))
                .size(20.0)
                .strong(),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(crate::i18n::tr("Pick a photo in Library to develop it.")).color(MUTED),
        );
        ui.add_space(20.0);
        if ui.button(crate::i18n::tr("Open Library")).clicked() {
            state.view_mode = ViewMode::Library;
            state.right_tab = RightTab::Export;
        }
    });
}

fn centered_message(ui: &mut egui::Ui, rect: Rect, title: &str, detail: &str, color: Color32) {
    let painter = ui.painter_at(rect);
    painter.text(
        rect.center() + Vec2::new(0.0, -36.0),
        Align2::CENTER_CENTER,
        title,
        FontId::proportional(18.0),
        color,
    );
    painter.text(
        rect.center() + Vec2::new(0.0, -8.0),
        Align2::CENTER_CENTER,
        detail,
        FontId::proportional(12.0),
        Color32::from_gray(180),
    );
}

fn loading_overlay(ui: &egui::Ui, rect: Rect, status: &str, animate: bool) {
    let painter = ui.painter_at(rect);
    let text = if status.is_empty() {
        "Loading preview…"
    } else {
        status
    };
    painter.text(
        rect.center() + Vec2::new(0.0, 20.0),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(13.0),
        Color32::from_gray(190),
    );
    if animate {
        ui.ctx().request_repaint();
    }
}

fn step(state: &mut AppState, worker: &Worker, delta: isize) {
    let Some(current) = state.current else {
        return;
    };
    if state.entries.is_empty() {
        return;
    }
    let last = state.entries.len() as isize - 1;
    let index = (current as isize + delta).clamp(0, last) as usize;
    if index != current {
        select_and_load(state, worker, index);
    }
}

pub fn panel(ui: &mut egui::Ui, state: &mut AppState, worker: &Worker) {
    ui.add_space(6.0);
    ui.heading(crate::i18n::tr("Develop"));
    ui.separator();

    let Some(index) = state.current else {
        ui.add_space(8.0);
        ui.label(RichText::new(crate::i18n::tr("No photo selected.")).color(MUTED));
        if ui.button(crate::i18n::tr("Open Library")).clicked() {
            state.view_mode = ViewMode::Library;
            state.right_tab = RightTab::Export;
        }
        return;
    };
    let Some(entry) = state.entries.get(index) else {
        ui.label(RichText::new(crate::i18n::tr("No photo selected.")).color(MUTED));
        return;
    };
    let name = entry.item.file_name.clone();
    let exif = entry.item.exif.clone();
    let path = entry.item.path.clone();
    let mut params = entry.item.params.clone();
    let status = entry.status.clone();
    let auto_applied = params.is_auto_applied;
    let token = state.proxy_token;
    let stats = state.selection_stats();
    let selected = state.current_is_selected();
    let loaded = state.after.is_some();

    ui.label(RichText::new(&name).strong());
    ui.label(RichText::new(format_exif(&exif)).small().color(MUTED));
    if auto_applied {
        ui.label(
            RichText::new(crate::i18n::tr("Auto balance applied"))
                .small()
                .color(ACCENT),
        );
    }
    if let Some(status) = &status
        && status.is_unsupported()
    {
        ui.add_space(8.0);
        ui.label(
            RichText::new(super::unsupported_reason(status))
                .small()
                .color(DANGER),
        );
        if ui.button(super::widgets::reveal_label()).clicked() {
            reveal_path(&path);
        }
        return;
    }

    ui.add_space(6.0);
    draw_histogram(ui, &state.histogram);
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(loaded, egui::Button::new(crate::i18n::tr("Auto Balance")))
            .on_hover_text(crate::i18n::tr(
                "Analyse the histogram and balance this photo",
            ))
            .clicked()
        {
            worker.send(Job::AutoTone { token });
        }
        if ui
            .add_enabled(state.can_undo(), egui::Button::new(crate::i18n::tr("Undo")))
            .on_hover_text(crate::i18n::tr("Undo (Ctrl+Z)"))
            .clicked()
            && let Some((token, params)) = state.undo()
        {
            worker.send(Job::RenderAfter { token, params });
        }
        if ui
            .add_enabled(state.can_redo(), egui::Button::new(crate::i18n::tr("Redo")))
            .on_hover_text(crate::i18n::tr("Redo (Ctrl+Shift+Z)"))
            .clicked()
            && let Some((token, params)) = state.redo()
        {
            worker.send(Job::RenderAfter { token, params });
        }
        if ui.button(crate::i18n::tr("Reset")).clicked()
            && let Some((token, params)) = state.reset_current()
        {
            worker.send(Job::RenderAfter { token, params });
            state.toast(crate::i18n::tr("Reset photo"), ToastKind::Info);
        }
        if ui.button(crate::i18n::tr("Copy")).clicked() {
            state.copy_current();
            state.toast(crate::i18n::tr("Copied settings"), ToastKind::Info);
        }
        if ui
            .add_enabled(
                state.clipboard.is_some() && stats.selected > 0,
                egui::Button::new(format!("Paste to {}", stats.selected)),
            )
            .clicked()
            && let Some(clipboard) = state.clipboard.clone()
        {
            let changed = state.paste_to_selected(&clipboard);
            if state.current_is_selected() {
                worker.send(Job::RenderAfter {
                    token: state.proxy_token,
                    params: clipboard,
                });
            }
            if changed > 0 {
                state.toast(
                    format!("Applied settings to {changed} photo(s)"),
                    ToastKind::Success,
                );
            }
        }
    });

    let as_shot = crate::raw_engine::decoder::as_shot_kelvin(&path);
    let mut changed = presets(ui, &mut params);
    changed |= sliders(ui, &mut params, as_shot);
    if changed {
        params.is_auto_applied = false;
        state.apply_params(params.clone());
        worker.send(Job::RenderAfter {
            token: state.proxy_token,
            params,
        });
    }

    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        let count = stats.selected;
        let sync = ui.add_enabled(
            count > 0,
            egui::Button::new(format!("Sync to selected ({count})"))
                .fill(super::widgets::ACCENT)
                .min_size(Vec2::new(0.0, 28.0)),
        );
        if sync.clicked() {
            let changed = state.sync_to_selected();
            if changed > 0 {
                state.toast(
                    format!("Applied settings to {changed} photo(s)"),
                    ToastKind::Success,
                );
            }
        }
        if selected {
            ui.label(
                RichText::new(crate::i18n::tr("current photo is in selection"))
                    .small()
                    .color(MUTED),
            );
        }
    });

    if !loaded {
        ui.add_space(6.0);
        if state.proxy_failed {
            ui.label(
                RichText::new(crate::i18n::tr("Preview failed to load"))
                    .small()
                    .color(DANGER),
            );
            ui.label(RichText::new(&state.status).small().color(MUTED));
        } else {
            ui.label(
                RichText::new(crate::i18n::tr("Loading full preview…"))
                    .small()
                    .color(MUTED),
            );
        }
    }
    ui.add_space(8.0);
    if ui.button(crate::i18n::tr("Open in Library")).clicked() {
        state.view_mode = ViewMode::Library;
        state.right_tab = RightTab::Export;
    }
}

fn presets(ui: &mut egui::Ui, params: &mut EditParams) -> bool {
    let mut changed = false;
    ui.add_space(6.0);
    egui::CollapsingHeader::new(
        RichText::new(crate::i18n::tr("Presets"))
            .strong()
            .color(Color32::from_gray(210)),
    )
    .default_open(false)
    .show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let list: &[(&str, EditParams)] = &[
                (
                    "Vivid",
                    EditParams {
                        contrast: 15,
                        highlights: 15,
                        shadows: 15,
                        whites: 10,
                        blacks: -10,
                        vibrance: 30,
                        saturation: 10,
                        ..EditParams::default()
                    },
                ),
                (
                    "Portrait",
                    EditParams {
                        exposure: 0.15,
                        contrast: 8,
                        highlights: 20,
                        shadows: 25,
                        vibrance: 10,
                        temperature: 6750,
                        tint: 4,
                        ..EditParams::default()
                    },
                ),
                (
                    "B&W",
                    EditParams {
                        contrast: 22,
                        highlights: 15,
                        shadows: 10,
                        whites: 15,
                        blacks: -15,
                        saturation: -100,
                        ..EditParams::default()
                    },
                ),
                (
                    "Low-light",
                    EditParams {
                        exposure: 0.65,
                        contrast: 10,
                        highlights: 25,
                        shadows: 45,
                        blacks: 10,
                        vibrance: 15,
                        ..EditParams::default()
                    },
                ),
            ];
            for (name, preset) in list {
                if ui.small_button(crate::i18n::tr(name)).clicked() {
                    *params = preset.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}

fn sliders(ui: &mut egui::Ui, params: &mut EditParams, as_shot: Option<f32>) -> bool {
    let mut changed = false;
    ui.add_space(6.0);
    egui::CollapsingHeader::new(
        RichText::new(crate::i18n::tr("Light"))
            .strong()
            .color(Color32::from_gray(210)),
    )
    .default_open(true)
    .show(ui, |ui| {
        changed |= slider_f32(
            ui,
            crate::i18n::tr("Exposure (EV)"),
            &mut params.exposure,
            -3.0..=3.0,
            0.0,
            " EV",
        );
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Contrast"),
            &mut params.contrast,
            -50..=50,
            0,
        );
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Highlights"),
            &mut params.highlights,
            -100..=100,
            0,
        );
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Shadows"),
            &mut params.shadows,
            -100..=100,
            0,
        );
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Whites"),
            &mut params.whites,
            -100..=100,
            0,
        );
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Blacks"),
            &mut params.blacks,
            -100..=100,
            0,
        );
    });

    ui.add_space(4.0);
    egui::CollapsingHeader::new(
        RichText::new(crate::i18n::tr("Color"))
            .strong()
            .color(Color32::from_gray(210)),
    )
    .default_open(true)
    .show(ui, |ui| {
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Vibrance"),
            &mut params.vibrance,
            -100..=100,
            0,
        );
        changed |= slider_i32(
            ui,
            crate::i18n::tr("Saturation"),
            &mut params.saturation,
            -100..=100,
            0,
        );
    });

    ui.add_space(4.0);
    egui::CollapsingHeader::new(
        RichText::new(crate::i18n::tr("White balance"))
            .strong()
            .color(Color32::from_gray(210)),
    )
    .default_open(true)
    .show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button(crate::i18n::tr("As Shot"))
                    .on_hover_text(crate::i18n::tr("Back to the camera white balance"))
                    .clicked()
                {
                    params.temperature = 6500;
                    params.tint = 0;
                    changed = true;
                }
            });
        });
        if let Some(as_shot) = as_shot {
            changed |= temp_slider(ui, &mut params.temperature, as_shot);
        } else {
            changed |= slider_u16(
                ui,
                crate::i18n::tr("Temp"),
                &mut params.temperature,
                2000..=10000,
                6500,
                " K",
            );
        }
        changed |= slider_i32(ui, crate::i18n::tr("Tint"), &mut params.tint, -100..=100, 0);
    });
    changed
}

fn slider_f32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    suffix: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let response = ui.add(
            egui::Slider::new(value, range)
                .text(label)
                .suffix(suffix)
                .fixed_decimals(2),
        );
        if response.double_clicked() {
            *value = default;
            changed = true;
        } else {
            changed |= response.changed();
        }
        if (*value - default).abs() > 1e-4
            && ui
                .small_button("×")
                .on_hover_text(crate::i18n::tr("Reset this slider"))
                .clicked()
        {
            *value = default;
            changed = true;
        }
    });
    changed
}

fn slider_i32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    default: i32,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let response = ui.add(egui::Slider::new(value, range).text(label));
        if response.double_clicked() {
            *value = default;
            changed = true;
        } else {
            changed |= response.changed();
        }
        if *value != default
            && ui
                .small_button("×")
                .on_hover_text(crate::i18n::tr("Reset this slider"))
                .clicked()
        {
            *value = default;
            changed = true;
        }
    });
    changed
}

fn slider_u16(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u16,
    range: std::ops::RangeInclusive<u16>,
    default: u16,
    suffix: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let response = ui.add(egui::Slider::new(value, range).text(label).suffix(suffix));
        if response.double_clicked() {
            *value = default;
            changed = true;
        } else {
            changed |= response.changed();
        }
        if *value != default
            && ui
                .small_button("×")
                .on_hover_text(crate::i18n::tr("Reset this slider"))
                .clicked()
        {
            *value = default;
            changed = true;
        }
    });
    changed
}

/// Temperature slider that shows absolute Kelvin anchored to the camera's
/// as-shot white balance (the underlying value stays relative to the reference).
fn temp_slider(ui: &mut egui::Ui, value: &mut u16, as_shot: f32) -> bool {
    use crate::raw_engine::color::{display_kelvin, slider_from_display};
    let mut changed = false;
    ui.horizontal(|ui| {
        let response = ui.add(
            egui::Slider::new(value, 2000..=10000)
                .text(crate::i18n::tr("Temp"))
                .custom_formatter(move |v, _| format!("{:.0} K", display_kelvin(v as f32, as_shot)))
                .custom_parser(move |s| {
                    s.trim()
                        .trim_end_matches(['K', 'k'])
                        .trim()
                        .parse::<f32>()
                        .ok()
                        .map(|k| slider_from_display(k, as_shot) as f64)
                }),
        );
        if response.double_clicked() {
            *value = 6500;
            changed = true;
        } else {
            changed |= response.changed();
        }
        if *value != 6500
            && ui
                .small_button("×")
                .on_hover_text(crate::i18n::tr("Reset this slider"))
                .clicked()
        {
            *value = 6500;
            changed = true;
        }
    });
    changed
}
