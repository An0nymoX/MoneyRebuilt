//! Start screen shown before a file is opened.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText, Ui};

use crate::app::{Action, SAMPLE_PATH};
use crate::theme::pal;
use crate::widgets;

pub fn show(ui: &mut Ui, recent: &[PathBuf]) -> Option<Action> {
    let p = pal(ui);
    let mut action = None;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.12).max(20.0));
        ui.label(RichText::new("◆").size(46.0).color(p.accent));
        ui.label(RichText::new(crate::i18n::t("MoneyRebuilt")).size(30.0).strong());
        ui.label(widgets::weak(ui, crate::i18n::t("A fast, modern personal-finance app that opens your Microsoft Money files.")));
        ui.add_space(24.0);

        ui.allocate_ui(egui::vec2(520.0, 10.0), |ui| {
            widgets::card(ui, |ui| {
                ui.set_width(488.0);
                ui.vertical_centered(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(crate::i18n::t("📂  Open a file (.mrb or Money .mny)…")).size(16.0))
                                .min_size(egui::vec2(320.0, 40.0)),
                        )
                        .clicked()
                    {
                        action = Some(Action::OpenDialog);
                    }
                    ui.add_space(6.0);
                    if ui
                        .add(egui::Button::new(RichText::new(crate::i18n::t("📄  Start a new file…")).size(15.0)).min_size(egui::vec2(320.0, 34.0)))
                        .clicked()
                    {
                        action = Some(Action::NewFile);
                    }
                    ui.add_space(6.0);
                    ui.label(widgets::weak(ui, crate::i18n::t("…or drag and drop a file onto this window.")).size(12.0));
                    if Path::new(SAMPLE_PATH).exists() {
                        ui.add_space(8.0);
                        if ui.link(crate::i18n::t("Try Money 2005's sample file")).clicked() {
                            action = Some(Action::OpenPath(PathBuf::from(SAMPLE_PATH)));
                        }
                    }
                });
                let recent: Vec<&PathBuf> = recent.iter().filter(|p| p.exists()).collect();
                if !recent.is_empty() {
                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(widgets::weak(ui, "RECENT").size(11.0).strong());
                    for path in recent {
                        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.horizontal(|ui| {
                            if ui.link(RichText::new(name).size(14.0)).clicked() {
                                action = Some(Action::OpenPath(path.clone()));
                            }
                            ui.label(widgets::weak(ui, path.parent().map(|d| d.display().to_string()).unwrap_or_default()).size(11.5));
                        });
                    }
                }
            });
        });
        ui.add_space(16.0);
        ui.label(
            widgets::weak(ui, crate::i18n::t("Money files open read-only and are never modified; convert one to a MoneyRebuilt file to edit it."))
                .size(12.0),
        );
    });
    action
}
