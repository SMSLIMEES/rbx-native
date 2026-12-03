//! Local copies of Roblox places on the page's side (the list and its
//! HTML are [`crate::local`]'s): saving one when Roblox can't be reached
//! or when asked, opening one, offering it when its place is opened, and
//! letting it go once the place is saved to Roblox.

use wasm_bindgen::prelude::*;
use web_sys::Element;

use super::{dom, with_app, AfterSave, App, Screen};
use crate::cloud::CloudTarget;
use crate::icons::symbols as s;
use crate::local::{self, LocalSave};
use crate::ui;

#[wasm_bindgen]
extern "C" {
    /// The host's local copies, as JSON (see [`crate::local`]).
    #[wasm_bindgen(js_namespace = rbxHost, js_name = localSaves)]
    fn local_saves() -> String;
    /// Whether the host keeps local copies (the Android and Windows apps).
    #[wasm_bindgen(js_namespace = rbxHost, js_name = localAvailable)]
    fn local_available() -> bool;
    /// Keeps `bytes` as `place`'s local copy; answered by `rbx_local_saved`.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = localSave)]
    fn local_save(universe: &str, place: &str, name: &str, bytes: &[u8]);
    /// Opens `place`'s local copy (answered like a download, through
    /// `rbxOpenCloud` with `local` set).
    #[wasm_bindgen(js_namespace = rbxHost, js_name = localOpen)]
    fn local_open(universe: &str, place: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = localDiscard)]
    fn local_discard(place: &str);
}

/// What the page is waiting on, or deciding about, for local copies.
#[derive(Default)]
pub(super) struct LocalView {
    pub list: Vec<LocalSave>,
    /// The open document is a local copy Roblox doesn't have yet.
    pub unsynced: bool,
    /// A local save under way.
    pub pending: Option<Pending>,
    /// The place a choice or confirmation dialog is about.
    pub asking: Option<(String, String)>,
    /// A local copy is being opened (a failure then offers no local copy).
    pub opening: bool,
}

pub(super) struct Pending {
    pub format: crate::document::Format,
    pub length: usize,
    pub after: AfterSave,
    pub name: String,
    /// The upload that failed first, when this one stands in for it:
    /// whether it was publishing, and Roblox's message.
    pub failed: Option<(bool, String)>,
}

// ---- calls from the host ---------------------------------------------------

/// The host's local copies changed.
#[wasm_bindgen]
pub fn rbx_local_changed() {
    with_app(|app| {
        app.local_refresh();
        match app.screen {
            Screen::Home | Screen::Cloud if app.overlay == super::Overlay::None => app.render(),
            Screen::Cloud => app.mark_local_rows(),
            _ => {}
        }
    });
}

/// A local save finished.
#[wasm_bindgen]
pub fn rbx_local_saved(ok: bool, message: String) {
    with_app(|app| app.local_saved(ok, &message));
}

impl App {
    pub(super) fn local_available(&self) -> bool {
        local_available()
    }

    pub(super) fn local_refresh(&mut self) {
        self.local.list = local::parse(&local_saves());
    }

    fn local_find(&self, place: &str) -> Option<&LocalSave> {
        local::find(&self.local.list, place)
    }

    /// The start screen's card of local copies.
    pub(super) fn local_home_section(&mut self) -> String {
        self.local_refresh();
        local::home_section(&self.local.list, &super::when_label)
    }

    /// Whether a recent-list entry is a local copy's place (the card above
    /// shows those).
    pub(super) fn local_hides_recent(&self, id: &str) -> bool {
        local::parse_recent_id(id).is_some_and(|(_, place)| self.local_find(&place).is_some())
    }

    /// The account screen: "local copy" on the places that have one.
    pub(super) fn mark_local_rows(&self) {
        for save in &self.local.list {
            let selector = format!(
                "[data-act=\"cloud-open\"][data-p=\"{}\"] .sup",
                save.place.replace(['"', '\\'], "")
            );
            if let Some(sup) = dom::query(&selector) {
                if sup.query_selector(".local-tag").ok().flatten().is_none() {
                    let _ = sup.insert_adjacent_html(
                        "beforeend",
                        &format!(
                            " <span class=\"local-tag\">{}</span>",
                            tr!("локальная копия", "local copy")
                        ),
                    );
                }
            }
        }
    }

    /// The document's titles: "local copy" while Roblox lacks it.
    pub(super) fn local_title(&self) {
        if !self.local.unsynced {
            return;
        }
        if let Some(sub) = dom::query("#doc-titles .subtitle") {
            if sub.query_selector(".local-tag").ok().flatten().is_none() {
                let _ = sub.insert_adjacent_html(
                    "afterbegin",
                    &format!(
                        "<span class=\"local-tag\" title=\"{}\">{}</span> ",
                        tr!(
                            "Сохранено только на этом устройстве — сохраните в Roblox, когда будет интернет",
                            "Saved on this device only — save it to Roblox once you're online"
                        ),
                        tr!("Не в Roblox", "Not on Roblox")
                    ),
                );
            }
        }
    }

    /// A place from the account or the recent list: its local copy, the
    /// version on Roblox, or a choice between them.
    pub(super) fn open_place(&mut self, universe: &str, place: &str) {
        if self.local_available() {
            self.local_refresh();
        }
        if let Some(save) = self.local_find(place).cloned() {
            self.local.asking = Some((universe.to_string(), place.to_string()));
            self.show_dialog(&ui::dialog(
                Some(s::CLOUD_OFF),
                tr!("Есть локальная копия", "There is a local copy"),
                &local::choice_body(&save, &super::when_full(save.time)),
                &[
                    ("local-pick-cloud", tr!("Из Roblox", "From Roblox"), "text"),
                    (
                        "local-pick-local",
                        tr!("Локальную копию", "The local copy"),
                        "filled",
                    ),
                ],
            ));
            return;
        }
        if !self.cloud.connected {
            self.snack(tr!(
                "Подключите аккаунт Roblox, чтобы скачать плейс",
                "Connect a Roblox account to download the place"
            ));
            return;
        }
        self.open_cloud_place(universe, place);
    }

    /// The `local-*` buttons.
    pub(super) fn local_act(&mut self, act: &str, element: &Element) {
        let data = |key: &str| element.get_attribute(key).unwrap_or_default();
        match act {
            "local-open" => self.open_local(&data("data-u"), &data("data-p")),
            "local-pick-local" => {
                if let Some((universe, place)) = self.local.asking.take() {
                    self.open_local(&universe, &place);
                }
            }
            "local-pick-cloud" => {
                if let Some((universe, place)) = self.local.asking.take() {
                    self.close_overlay();
                    if self.cloud.connected {
                        self.open_cloud_place(&universe, &place);
                    } else {
                        self.snack(tr!(
                            "Подключите аккаунт Roblox, чтобы скачать плейс",
                            "Connect a Roblox account to download the place"
                        ));
                    }
                }
            }
            "local-delete" => {
                let (universe, place) = (data("data-u"), data("data-p"));
                let Some(save) = self.local_find(&place).cloned() else {
                    return;
                };
                self.local.asking = Some((universe, place));
                self.show_dialog(&ui::dialog(
                    Some(s::DELETE),
                    tr!("Удалить локальную копию?", "Delete the local copy?"),
                    &local::delete_body(&save),
                    &[
                        ("dismiss", tr!("Отмена", "Cancel"), "text"),
                        ("local-delete-ok", tr!("Удалить", "Delete"), "filled"),
                    ],
                ));
            }
            "local-delete-ok" => {
                if let Some((_, place)) = self.local.asking.take() {
                    self.close_overlay();
                    local_discard(&place);
                    let open_here = self
                        .cloud_target
                        .as_ref()
                        .is_some_and(|target| target.place == place);
                    if open_here {
                        self.local.unsynced = false;
                    }
                    self.snack(tr!("Локальная копия удалена", "The local copy is deleted"));
                }
            }
            "local-save" => {
                self.close_overlay();
                self.save_local(AfterSave::Nothing, None);
            }
            _ => {}
        }
    }

    fn open_local(&mut self, universe: &str, place: &str) {
        let name = self
            .local_find(place)
            .map(|save| save.name.clone())
            .unwrap_or_else(|| crate::cloud::place_file_name("", place));
        self.cloud_loading = Some(CloudTarget {
            universe: universe.to_string(),
            place: place.to_string(),
            name: name.clone(),
            publish_only: !self.cloud.can_save(universe),
        });
        self.close_overlay();
        self.screen = Screen::Loading;
        self.set_screen(&ui::loading(&name));
        self.local.opening = true;
        local_open(universe, place);
    }

    /// A local copy arrived and is open now.
    pub(super) fn local_opened(&mut self) {
        self.local.opening = false;
        self.local.unsynced = true;
        self.local_title();
        let when = self
            .cloud_target
            .as_ref()
            .and_then(|target| self.local_find(&target.place))
            .map(|save| super::when_full(save.time))
            .unwrap_or_default();
        self.snack(&trf!(
            "Открыта локальная копия от {when} — в Roblox её ещё нет",
            "The local copy from {when} is open — Roblox doesn't have it yet"
        ));
    }

    /// Keeps the open place on the device until it reaches Roblox.
    /// `failed`: the upload this stands in for (publishing, the message).
    pub(super) fn save_local(&mut self, after: AfterSave, failed: Option<(bool, String)>) {
        let Some(target) = self.cloud_target.clone() else {
            return;
        };
        let Some(document) = self.document.as_ref() else {
            return;
        };
        if self.local.pending.is_some() {
            return;
        }
        let format = document.format();
        match document.encode(format) {
            Ok(bytes) => {
                let name = document.name().to_string();
                self.local.pending = Some(Pending {
                    format,
                    length: bytes.len(),
                    after,
                    name: name.clone(),
                    failed,
                });
                local_save(&target.universe, &target.place, &name, &bytes);
            }
            Err(err) => {
                let message = trf!(
                    "Не удалось собрать файл: {err}",
                    "Couldn't build the file: {err}"
                );
                match failed {
                    Some((publish, cloud)) => self.upload_failed_dialog(publish, &cloud, &message),
                    None => self.snack(&message),
                }
            }
        }
    }

    fn local_saved(&mut self, ok: bool, message: &str) {
        let Some(pending) = self.local.pending.take() else {
            return;
        };
        if !ok {
            let message = trf!(
                "Не удалось сохранить локально: {message}",
                "Couldn't save locally: {message}"
            );
            match pending.failed {
                Some((publish, cloud)) => self.upload_failed_dialog(publish, &cloud, &message),
                None => self.snack(&message),
            }
            return;
        }
        self.local.unsynced = true;
        let text = tr!(
            "Сохранено локально — до сохранения в Roblox",
            "Saved locally — until it's saved to Roblox"
        );
        self.mark_saved(
            &pending.name,
            pending.format,
            pending.length,
            pending.after,
            text,
        );
        self.local_title();
        if let Some((publish, cloud)) = pending.failed {
            self.clear_snack();
            self.show_dialog(&ui::dialog(
                Some(s::CLOUD_OFF),
                if publish {
                    tr!("Не удалось опубликовать — сохранено локально", "Couldn't publish — saved locally")
                } else {
                    tr!("Не удалось сохранить в Roblox — сохранено локально", "Couldn't save to Roblox — saved locally")
                },
                &trf!(
                    "{}<br><br>Правки сохранены на этом устройстве. Локальная копия хранится, пока плейс не сохранится в Roblox, — её видно на главном экране. Сохраните в Roblox ещё раз, когда будет интернет.",
                    "{}<br><br>Your edits are saved on this device. The local copy stays until the place is saved to Roblox — it shows on the start screen. Save to Roblox again once you're online.",
                    ui::esc(&cloud)
                ),
                &[
                    ("dismiss", tr!("Понятно", "OK"), "text"),
                    ("save", tr!("Повторить", "Try again"), "text"),
                ],
            ));
        }
    }

    /// An upload failed and no local copy could stand in for it.
    pub(super) fn upload_failed_dialog(&mut self, publish: bool, message: &str, local: &str) {
        self.clear_snack();
        let local = if local.is_empty() {
            String::new()
        } else {
            format!("<br><br>{}", ui::esc(local))
        };
        self.show_dialog(&ui::dialog(
            Some(s::CLOUD_OFF),
            if publish {
                tr!("Не удалось опубликовать", "Couldn't publish")
            } else {
                tr!("Не удалось сохранить в Roblox", "Couldn't save to Roblox")
            },
            &trf!(
                "{}{local}<br><br>Правки остались в приложении — можно попробовать ещё раз или сохранить копию в файл.",
                "{}{local}<br><br>Your edits are still in the app — try again or save a copy to a file.",
                ui::esc(message)
            ),
            &[
                ("dismiss", tr!("Понятно", "OK"), "text"),
                ("save-as", tr!("Сохранить копию", "Save a copy"), "text"),
            ],
        ));
    }

    /// The document reached Roblox (at `place`): that place's local copy
    /// has done its job.
    pub(super) fn local_uploaded(&mut self, place: &str) {
        self.local.unsynced = false;
        if self.local_find(place).is_some() {
            local_discard(place);
            self.local.list.retain(|save| save.place != place);
        }
    }

    /// The download failed: offer the local copy, if there is one.
    pub(super) fn local_offer_after_failure(
        &mut self,
        place: &str,
        universe: &str,
        message: &str,
    ) -> bool {
        if std::mem::take(&mut self.local.opening) || !self.local_available() {
            return false;
        }
        self.local_refresh();
        let Some(save) = self.local_find(place).cloned() else {
            return false;
        };
        self.local.asking = Some((universe.to_string(), place.to_string()));
        self.show_dialog(&ui::dialog(
            Some(s::CLOUD_OFF),
            tr!("Не удалось скачать плейс", "Couldn't download the place"),
            &trf!(
                "{}<br><br>На устройстве есть локальная копия от {} — её можно открыть без интернета.",
                "{}<br><br>There is a local copy from {} on this device — it opens without the internet.",
                ui::esc(message),
                ui::esc(&super::when_full(save.time))
            ),
            &[
                ("dismiss", tr!("Закрыть", "Close"), "text"),
                ("local-pick-local", tr!("Открыть локальную", "Open the local copy"), "filled"),
            ],
        ));
        true
    }
}
