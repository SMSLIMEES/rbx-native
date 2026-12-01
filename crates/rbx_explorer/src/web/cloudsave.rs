//! Saving to Roblox from the page: Studio's five ways (save, save with
//! notes, save as, publish, publish as), the uploads they start and what
//! comes back. The HTML is [`crate::save_ui`]'s.

use web_sys::Element;

use super::{
    cloud_add_place, cloud_attach_key, cloud_detach_key, cloud_group, cloud_upload, dom, AfterSave,
    App,
};
use crate::cloud::{place_file_name, place_id_from, CloudTarget};
use crate::document::{Format, Kind};
use crate::icons::symbols as s;
use crate::save_ui::{self, check_notes, notes_fields, place_picker};
use crate::ui::{self, MenuItem};

/// An upload in flight.
pub(super) struct Upload {
    pub format: Format,
    pub length: usize,
    pub publish: bool,
    pub after: AfterSave,
    /// Where it goes: the document's own place, or one picked with "as".
    pub target: CloudTarget,
    /// Whether the version gets a name and notes.
    pub notes: bool,
}

/// "Save as" / "publish as" under way.
pub(super) struct Pick {
    pub publish: bool,
    /// The place picked, while its confirmation shows.
    pub target: Option<CloudTarget>,
    /// A place added by ID is being looked up; the list comes back when
    /// it is.
    pub waiting: bool,
}

impl App {
    /// The menu's Roblox entries for the open document.
    pub(super) fn cloud_menu_items(&self) -> Vec<Option<MenuItem<'static>>> {
        let bound = self.cloud_target.is_some();
        let place = self
            .document
            .as_ref()
            .is_some_and(|document| document.kind() != Kind::Model);
        let can_upload = place && self.cloud.available && self.cloud.connected;
        let publish_only = self
            .cloud_target
            .as_ref()
            .map_or(!self.cloud.can_save_any(), |target| target.publish_only);
        save_ui::menu_items(bound, can_upload, publish_only)
    }

    /// Whether uploads from here can only publish (a roblox.com sign-in).
    fn publish_only(&self) -> bool {
        self.cloud_target
            .as_ref()
            .map_or(!self.cloud.can_save_any(), |target| target.publish_only)
    }

    pub(super) fn cloud_save_act(&mut self, act: &str, element: &Element) {
        match act {
            "cloud-save" => {
                if self.publish_only() {
                    self.needs_key_dialog(false);
                } else {
                    self.close_overlay();
                    self.upload(false, AfterSave::Nothing);
                }
            }
            "cloud-save-notes" => {
                if self.publish_only() {
                    self.needs_key_dialog(false);
                    return;
                }
                let name = self.target_label();
                self.show_dialog(&ui::dialog(
                    Some(s::EDIT_NOTE),
                    tr!("Сохранить с заметками", "Save with notes"),
                    &format!(
                        "{}{}",
                        trf!(
                            "«{}» сохранится в Roblox как новая версия с названием и заметками — их видно в истории версий плейса в Studio. Игроки получат её после публикации.",
                            "“{}” is saved to Roblox as a new version with a name and notes — they show in the place's version history in Studio. Players get it once it's published.",
                            ui::esc(&name)
                        ),
                        notes_fields(true)
                    ),
                    &[
                        ("dismiss", tr!("Отмена", "Cancel"), "text"),
                        ("cloud-notes-ok", tr!("Сохранить", "Save"), "filled"),
                    ],
                ));
                focus_title();
            }
            "cloud-notes-ok" => {
                if let Some((title, notes)) = read_notes(true) {
                    self.close_overlay();
                    if let Some(target) = self.cloud_target.clone() {
                        self.upload_to(target, false, AfterSave::Nothing, &title, &notes);
                    }
                }
            }
            "cloud-publish" => {
                let name = self.target_label();
                self.show_dialog(&ui::dialog(
                    Some(s::PUBLISH),
                    tr!("Опубликовать?", "Publish?"),
                    &format!(
                        "{}{}{}",
                        trf!(
                            "«{}» станет новой опубликованной версией: её получат новые серверы игры. Уже запущенные серверы доработают на старой.",
                            "“{}” becomes the new published version: new game servers get it. Running servers finish on the old one.",
                            ui::esc(&name)
                        ),
                        if self.publish_only() {
                            tr!("<br><br>При входе через roblox.com Roblox сохраняет плейс только публикацией. Чтобы сохранять без публикации, подключите API-ключ.", "<br><br>With a roblox.com sign-in, Roblox saves a place only by publishing. To save without publishing, connect an API key.")
                        } else {
                            ""
                        },
                        notes_hint(),
                    ),
                    &[
                        ("dismiss", tr!("Отмена", "Cancel"), "text"),
                        ("cloud-publish-ok", tr!("Опубликовать", "Publish"), "filled"),
                    ],
                ));
            }
            "cloud-publish-ok" => {
                if let Some((title, notes)) = read_notes(false) {
                    self.close_overlay();
                    if let Some(target) = self.cloud_target.clone() {
                        self.upload_to(target, true, AfterSave::Nothing, &title, &notes);
                    }
                }
            }
            "cloud-save-as" | "cloud-publish-as" => {
                let publish = act == "cloud-publish-as";
                if !publish && self.publish_only() {
                    self.needs_key_dialog(true);
                    return;
                }
                if !self.cloud.connected {
                    self.close_overlay();
                    self.snack(tr!(
                        "Сначала подключите аккаунт Roblox на главном экране",
                        "Connect a Roblox account on the home screen first"
                    ));
                    return;
                }
                self.pick = Some(Pick {
                    publish,
                    target: None,
                    waiting: false,
                });
                self.show_picker();
            }
            "cloud-pick-back" => {
                if let Some(pick) = self.pick.as_mut() {
                    pick.target = None;
                }
                self.show_picker();
            }
            "cloud-pick-group" => {
                if let Some(id) = element.get_attribute("data-key") {
                    element.set_inner_html(&format!(
                        "<span class=\"txt\"><div class=\"head\">{}</div></span>",
                        tr!("Загружаю…", "Loading…")
                    ));
                    cloud_group(&id);
                }
            }
            "cloud-pick-id" => self.show_dialog(&ui::dialog(
                Some(s::ADD),
                tr!("Плейс по ID", "A place by ID"),
                tr!("<div style=\"margin-bottom:16px\">ID плейса или ссылка на игру — например, <span style=\"font-family:var(--font-mono)\">roblox.com/games/123456789</span>. Нужны права на редактирование этой игры.</div><label class=\"field\"><input id=\"pick-place\" type=\"text\" inputmode=\"url\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"123456789\"><span class=\"lbl\">Плейс</span></label>", "<div style=\"margin-bottom:16px\">A place ID or a game link — for example, <span style=\"font-family:var(--font-mono)\">roblox.com/games/123456789</span>. You need edit rights to that game.</div><label class=\"field\"><input id=\"pick-place\" type=\"text\" inputmode=\"url\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"123456789\"><span class=\"lbl\">Place</span></label>"),
                &[
                    ("cloud-pick-back", tr!("Назад", "Back"), "text"),
                    ("cloud-pick-id-ok", tr!("Найти", "Find"), "text"),
                ],
            )),
            "cloud-pick-id-ok" => {
                let text = dom::input("pick-place")
                    .map(|input| input.value())
                    .unwrap_or_default();
                match place_id_from(&text) {
                    Some(place) => {
                        if let Some(pick) = self.pick.as_mut() {
                            pick.waiting = true;
                        }
                        self.close_overlay();
                        self.snack(tr!("Ищу плейс…", "Looking up the place…"));
                        cloud_add_place(&place);
                    }
                    None => self.snack(tr!(
                        "Не вижу ID плейса — нужны цифры",
                        "No place ID found — digits are needed"
                    )),
                }
            }
            "cloud-pick" => {
                let (Some(universe), Some(place)) =
                    (element.get_attribute("data-u"), element.get_attribute("data-p"))
                else {
                    return;
                };
                self.confirm_pick(&universe, &place);
            }
            "cloud-key-add" => self.key_attach_dialog(),
            "cloud-key-add-ok" => {
                let key = dom::input("attach-key")
                    .map(|input| input.value().trim().to_string())
                    .unwrap_or_default();
                if key.len() < 20 {
                    dom::set_html(
                        "v-error",
                        tr!("Вставьте ключ целиком", "Paste the whole key"),
                    );
                    dom::set_hidden("v-error", false);
                    return;
                }
                self.close_overlay();
                self.key_wait = true;
                self.snack(tr!("Проверяю ключ…", "Checking the key…"));
                cloud_attach_key(&key);
            }
            "cloud-key-remove" => self.show_dialog(&ui::dialog(
                Some(s::KEY),
                tr!("Убрать API-ключ?", "Remove the API key?"),
                tr!("Ключ будет удалён с телефона, вход останется — публиковать можно будет и дальше, а сохранять без публикации нет. Сам ключ в Roblox продолжит действовать: отзовите его в Creator Dashboard, если он больше не нужен.", "The key is removed from the phone; the sign-in stays — you can still publish, but not save without publishing. The key itself keeps working in Roblox: revoke it in Creator Dashboard if you no longer need it."),
                &[
                    ("dismiss", tr!("Отмена", "Cancel"), "text"),
                    ("cloud-key-remove-ok", tr!("Убрать", "Remove"), "text danger"),
                ],
            )),
            "cloud-key-remove-ok" => {
                self.close_overlay();
                cloud_detach_key();
            }
            "cloud-as-ok" => {
                let Some(pick) = self.pick.as_ref() else {
                    return;
                };
                let publish = pick.publish;
                let Some(target) = pick.target.clone() else {
                    return;
                };
                let Some((title, notes)) = read_notes(false) else {
                    return;
                };
                self.pick = None;
                self.close_overlay();
                self.upload_to(target, publish, AfterSave::Nothing, &title, &notes);
            }
            _ => {}
        }
    }

    /// The document's place name, for the dialogs.
    fn target_label(&self) -> String {
        self.cloud_target
            .as_ref()
            .map(|target| target.name.trim_end_matches(".rbxl").to_string())
            .unwrap_or_default()
    }

    /// Saving (not publishing) asked of a roblox.com sign-in that has no
    /// key for this game: offer to add one, or to publish instead.
    fn needs_key_dialog(&mut self, picking: bool) {
        let body = if self.cloud.has_key {
            tr!("API-ключ этого аккаунта не даёт доступа к этой игре, а без ключа Roblox даёт только публиковать. Добавьте игру в разрешение <b>universe-places</b> ключа (или выключите у него <b>Restrict by Experience</b>) и нажмите «Обновить» на экране аккаунта — или замените ключ.<br><br>Игры, которыми с вами поделились другие (Team Create), ключ не охватывает: их можно только публиковать.", "This account's API key has no access to this game, and without a key Roblox only lets you publish. Add the game to the key's <b>universe-places</b> permission (or turn off its <b>Restrict by Experience</b>) — or replace the key.<br><br>Games others shared with you (Team Create) are beyond any key of yours: those can only be published.")
        } else {
            tr!("При входе через roblox.com Roblox даёт только публиковать плейс. Чтобы сохранять версии без публикации (как «Сохранить в Roblox» в Studio), добавьте к этому аккаунту API-ключ Open Cloud — новый аккаунт для этого не нужен.", "With a roblox.com sign-in, Roblox only lets you publish a place. To save versions without publishing (like Studio's “Save to Roblox”), add an Open Cloud API key to this account — no new account needed.")
        };
        self.show_dialog(&ui::dialog(
            Some(s::KEY),
            tr!("Нужен API-ключ", "An API key is needed"),
            body,
            &[
                ("dismiss", tr!("Отмена", "Cancel"), "text"),
                (
                    if picking {
                        "cloud-publish-as"
                    } else {
                        "cloud-publish"
                    },
                    if picking {
                        tr!("Опубликовать как…", "Publish as…")
                    } else {
                        tr!("Опубликовать…", "Publish…")
                    },
                    "text",
                ),
                (
                    "cloud-key-add",
                    if self.cloud.has_key {
                        tr!("Заменить ключ", "Replace key")
                    } else {
                        tr!("Добавить ключ", "Add key")
                    },
                    "filled",
                ),
            ],
        ));
    }

    /// Adding (or replacing) a sign-in's API key.
    pub(super) fn key_attach_dialog(&mut self) {
        self.show_dialog(&ui::dialog(
            Some(s::KEY),
            if self.cloud.has_key {
                tr!("Заменить API-ключ", "Replace the API key")
            } else {
                tr!("API-ключ для сохранения", "An API key for saving")
            },
            &ui::key_attach_body(&self.cloud.user_label()),
            &[
                ("dismiss", tr!("Отмена", "Cancel"), "text"),
                ("cloud-key-add-ok", tr!("Добавить", "Add"), "filled"),
            ],
        ));
        if let Some(input) = dom::input("attach-key") {
            let _ = input.focus();
        }
    }

    /// The list of places to go over.
    fn show_picker(&mut self) {
        let Some(pick) = self.pick.as_ref() else {
            return;
        };
        let title = if pick.publish {
            tr!("Опубликовать как…", "Publish as…")
        } else {
            tr!("Сохранить в Roblox как…", "Save to Roblox as…")
        };
        let body = format!(
            "<div class=\"pl-intro\">{}</div>{}",
            tr!(
                "Выберите плейс — файл заменит его текущую версию.",
                "Pick a place — the file replaces its current version."
            ),
            place_picker(&self.cloud, self.cloud_target.as_ref())
        );
        self.show_dialog(&ui::dialog(
            None,
            title,
            &body,
            &[("dismiss", tr!("Отмена", "Cancel"), "text")],
        ));
        if let Some(dialog) = dom::query(".dialog") {
            let _ = dialog.class_list().add_1("wide");
        }
    }

    /// The account's places changed: a group's games or a place added by
    /// ID arrived while the picker is open.
    pub(super) fn cloud_changed_saves(&mut self) {
        // A key added or removed changes what "save" can do here.
        if let Some(target) = self.cloud_target.as_mut() {
            target.publish_only = !self.cloud.can_save(&target.universe);
        }
        if self.key_wait && !self.cloud.busy {
            self.key_wait = false;
            if self.cloud.error.is_empty() {
                self.snack(tr!(
                    "Ключ добавлен — теперь можно сохранять без публикации",
                    "Key added — you can now save without publishing"
                ));
            } else {
                let error = self.cloud.error.clone();
                self.show_dialog(&ui::dialog(
                    Some(s::KEY),
                    tr!("Ключ не добавлен", "The key wasn't added"),
                    &ui::esc(&error),
                    &[
                        ("dismiss", tr!("Понятно", "OK"), "text"),
                        ("cloud-key-add", tr!("Ещё раз", "Try again"), "text"),
                    ],
                ));
            }
        }
        let Some(pick) = self.pick.as_mut() else {
            return;
        };
        if pick.waiting {
            if self.cloud.busy {
                return;
            }
            pick.waiting = false;
            let error = self.cloud.error.clone();
            self.clear_snack();
            self.show_picker();
            if !error.is_empty() {
                self.snack(&error);
            }
        } else if dom::by_id("pick-list").is_some() {
            let scroll = dom::query(".dialog").map_or(0, |dialog| dialog.scroll_top());
            self.show_picker();
            if let Some(dialog) = dom::query(".dialog") {
                dialog.set_scroll_top(scroll);
            }
        }
    }

    /// "Go over this place?" — with the notes fields when publishing.
    fn confirm_pick(&mut self, universe: &str, place: &str) {
        if self.pick.as_ref().is_some_and(|pick| !pick.publish) && !self.cloud.can_save(universe) {
            self.needs_key_dialog(true);
            return;
        }
        let (game, place_name, file) = match self.cloud.place(universe, place) {
            Some((found_universe, found)) => (
                if found_universe.name.is_empty() {
                    found_universe.id.clone()
                } else {
                    found_universe.name.clone()
                },
                if found.name.is_empty() {
                    found.id.clone()
                } else {
                    found.name.clone()
                },
                place_file_name(&found.name, place),
            ),
            None => (
                universe.to_string(),
                place.to_string(),
                place_file_name("", place),
            ),
        };
        let target = CloudTarget {
            universe: universe.to_string(),
            place: place.to_string(),
            name: file,
            publish_only: !self.cloud.can_save(universe),
        };
        let Some(pick) = self.pick.as_mut() else {
            return;
        };
        let publish = pick.publish;
        pick.target = Some(target);
        let same = self
            .cloud_target
            .as_ref()
            .is_some_and(|current| current.place == place);
        let what = if publish {
            tr!(
                "опубликованной версией — её получат новые серверы игры",
                "published version — new game servers get it"
            )
        } else {
            tr!(
                "сохранённой версией — её увидят в Studio, а игроки получат после публикации",
                "saved version — Studio sees it, players get it once it's published"
            )
        };
        let mut body = trf!(
            "Плейс «{}» игры «{}» получит этот файл новой {}. Прежние версии останутся в истории версий плейса — к ним можно вернуться в Studio.",
            "Place “{}” of “{}” gets this file as its new {}. Earlier versions stay in the place's version history — you can go back to them in Studio.",
            ui::esc(&place_name),
            ui::esc(&game),
            what
        );
        if !same {
            body.push_str(tr!(
                "<br><br>Дальше «Сохранить» и «Опубликовать» будут отправлять файл в этот плейс.",
                "<br><br>From then on, “Save” and “Publish” send the file to this place."
            ));
        }
        if publish {
            body.push_str(&notes_hint());
        }
        self.show_dialog(&ui::dialog(
            Some(if publish {
                s::PUBLISHED_WITH_CHANGES
            } else {
                s::DRIVE_FILE_MOVE
            }),
            if publish {
                tr!("Опубликовать в этот плейс?", "Publish to this place?")
            } else {
                tr!("Сохранить поверх плейса?", "Save over this place?")
            },
            &body,
            &[
                (
                    "cloud-pick-back",
                    tr!("Другой плейс", "Another place"),
                    "text",
                ),
                (
                    "cloud-as-ok",
                    if publish {
                        tr!("Опубликовать", "Publish")
                    } else {
                        tr!("Заменить", "Replace")
                    },
                    "filled",
                ),
            ],
        ));
    }

    /// Sends the document to its own place as a new version: saved (only
    /// Studio sees it) or published (new servers run it).
    pub(super) fn upload(&mut self, publish: bool, after: AfterSave) {
        if let Some(target) = self.cloud_target.clone() {
            self.upload_to(target, publish, after, "", "");
        }
    }

    /// Sends the document to `target`; `title` and `notes` name the new
    /// version when not empty.
    fn upload_to(
        &mut self,
        target: CloudTarget,
        publish: bool,
        after: AfterSave,
        title: &str,
        notes: &str,
    ) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        if self.pending_cloud.is_some() {
            self.snack(tr!(
                "Уже отправляю — подождите",
                "Already uploading — please wait"
            ));
            return;
        }
        if document.kind() == Kind::Model {
            self.snack(tr!(
                "Модель нельзя сохранить как плейс",
                "A model can't be saved as a place"
            ));
            return;
        }
        // A sign-in can't save without publishing (the menu explains it).
        let publish = publish || target.publish_only;
        let format = document.format();
        match document.encode(format) {
            Ok(bytes) => {
                let with_notes = !title.trim().is_empty() || !notes.trim().is_empty();
                self.snack(if publish {
                    tr!("Публикую в Roblox…", "Publishing to Roblox…")
                } else {
                    tr!("Сохраняю в Roblox…", "Saving to Roblox…")
                });
                cloud_upload(
                    &target.universe,
                    &target.place,
                    &bytes,
                    format == Format::Xml,
                    publish,
                    title.trim(),
                    notes.trim(),
                );
                self.pending_cloud = Some(Upload {
                    format,
                    length: bytes.len(),
                    publish,
                    after,
                    target,
                    notes: with_notes,
                });
            }
            Err(err) => self.snack(&trf!(
                "Не удалось собрать файл: {err}",
                "Couldn't build the file: {err}"
            )),
        }
    }

    pub(super) fn cloud_uploaded(
        &mut self,
        ok: bool,
        version: f64,
        message: &str,
        notes_error: &str,
    ) {
        let Some(upload) = self.pending_cloud.take() else {
            return;
        };
        if !ok {
            // The "sending…" note is stale under the dialog.
            self.clear_snack();

            self.show_dialog(&ui::dialog(
                Some(s::CLOUD_OFF),
                if upload.publish {
                    tr!("Не удалось опубликовать", "Couldn't publish")
                } else {
                    tr!("Не удалось сохранить в Roblox", "Couldn't save to Roblox")
                },
                &trf!("{}<br><br>Правки остались в приложении — можно попробовать ещё раз или сохранить копию в файл.", "{}<br><br>Your edits are still in the app — try again or save a copy to a file.",
                    ui::esc(message)
                ),
                &[("dismiss", tr!("Понятно", "OK"), "text"), ("save-as", tr!("Сохранить копию", "Save a copy"), "text")],
            ));
            return;
        }
        let moved = self
            .cloud_target
            .as_ref()
            .is_none_or(|current| current.place != upload.target.place);
        let name = if moved {
            // "As": the document is that place's now.
            upload.target.name.clone()
        } else {
            self.document
                .as_ref()
                .map(|document| document.name().to_string())
                .unwrap_or_default()
        };
        let what = match (upload.publish, moved) {
            (true, false) => tr!("Опубликовано", "Published").to_string(),
            (false, false) => tr!("Сохранено в Roblox", "Saved to Roblox").to_string(),
            (true, true) => trf!(
                "Опубликовано в «{}»",
                "Published to “{}”",
                upload.target.name.trim_end_matches(".rbxl")
            ),
            (false, true) => trf!(
                "Сохранено в «{}»",
                "Saved to “{}”",
                upload.target.name.trim_end_matches(".rbxl")
            ),
        };
        let mut text = if version > 0.0 {
            trf!("{what} · версия {version}", "{what} · version {version}")
        } else {
            what
        };
        if upload.notes && notes_error.is_empty() {
            text.push_str(tr!(" · с заметками", " · with notes"));
        }
        if moved {
            self.cloud_target = Some(upload.target);
            self.writable = false;
        }
        self.mark_saved(&name, upload.format, upload.length, upload.after, &text);
        if upload.notes && !notes_error.is_empty() {
            self.show_dialog(&ui::dialog(
                Some(s::EDIT_NOTE),
                tr!("Версия сохранена без заметок", "The version was saved without notes"),
                &trf!(
                    "Файл отправлен в Roblox, но название и заметки к версии не сохранились.<br><br>{}",
                    "The file reached Roblox, but the version's name and notes weren't saved.<br><br>{}",
                    ui::esc(notes_error)
                ),
                &[("dismiss", tr!("Понятно", "OK"), "text")],
            ));
        }
    }
}

/// The optional notes fields under a publish confirmation.
fn notes_hint() -> String {
    format!(
        "<div class=\"notes-opt\">{}</div>{}",
        tr!(
            "Можно подписать версию — это видно в истории версий:",
            "You can name the version — it shows in the version history:"
        ),
        notes_fields(false)
    )
}

fn focus_title() {
    if let Some(input) = dom::input("v-title") {
        let _ = input.focus();
    }
}

/// The notes fields' values, or `None` (with the error shown under them)
/// when they break Studio's limits. No fields: empty notes.
fn read_notes(required: bool) -> Option<(String, String)> {
    let title = dom::input("v-title")
        .map(|input| input.value())
        .unwrap_or_default();
    let notes = dom::textarea("v-notes")
        .map(|area| area.value())
        .unwrap_or_default();
    match check_notes(&title, &notes, required) {
        Some(error) => {
            dom::set_html("v-error", &ui::esc(error));
            dom::set_hidden("v-error", false);
            focus_title();
            None
        }
        None => Some((title, notes)),
    }
}
