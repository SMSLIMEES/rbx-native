//! The HTML every screen is made of, written by Rust so the markup, the
//! strings and the logic deciding what shows live in one tested place. The
//! classes are `web/style.css`'s; interactive elements carry `data-act` (and
//! `data-ref`, an instance's referent) for the one delegated click handler
//! in `web`.

use std::fmt::Write;

use rbx_dom::{Ref, WeakDom};

use crate::cloud::{CloudState, CloudView, Section, Universe};
use crate::complete::{Completion, Kind as SuggestionKind};
use crate::document::{script_kind, Document, Format, Kind, ScriptKind};
use crate::explorer::{find_folded, path_names, Explorer, Row};
use crate::highlight::{push_escaped, render_line, State};
use crate::icons::{class_icon, icon, svg, symbols as s};
use crate::props::{self, group_digits, human_bytes, plural, Value};

thread_local! {
    /// Whether the page uses the desktop layout (a computer: Explorer,
    /// code and Properties side by side, mouse-sized rows).
    static DESKTOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Switches the markup between the phone and desktop layouts.
pub fn set_desktop(on: bool) {
    DESKTOP.with(|cell| cell.set(on));
}

pub fn desktop() -> bool {
    DESKTOP.with(std::cell::Cell::get)
}

/// Height of a tree row, matching `.node` (and `.desk .node`) in the
/// stylesheet.
pub fn row_height() -> f64 {
    if desktop() {
        28.0
    } else {
        48.0
    }
}

/// How far each tree level is indented, in pixels.
fn indent() -> u32 {
    if desktop() {
        16
    } else {
        20
    }
}

/// `text` escaped for HTML content and attributes.
pub fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_escaped(&mut out, text);
    out
}

pub(crate) fn icon_sm(path: &str) -> String {
    svg(path, "i sm")
}

pub(crate) fn icon_btn(act: &str, path: &str, label: &str, extra: &str) -> String {
    format!(
        "<button class=\"icon-btn st{extra}\" data-act=\"{act}\" aria-label=\"{label}\" title=\"{label}\">{}</button>",
        icon(path)
    )
}

/// "Место · бинарный · 4,2 МБ".
pub fn describe_file(kind: Kind, format: Format, bytes: usize) -> String {
    let kind = match (kind, format) {
        (_, Format::Script) => tr!("Скрипт", "Script"),
        (Kind::Place, _) => tr!("Место", "Place"),
        (Kind::Model, _) => tr!("Модель", "Model"),
    };
    let format = match format {
        Format::Binary => tr!("бинарный", "binary"),
        Format::Xml => "XML",
        Format::Script => "Luau",
    };
    format!("{kind} · {format} · {}", human_bytes(bytes))
}

/// A file the host remembers (Android keeps the document's permission).
pub struct Recent {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub when: String,
}

fn file_icon(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".rbxl") || lower.ends_with(".rbxlx") {
        s::C_PUBLIC
    } else if crate::document::is_script_file_name(&lower) {
        s::CODE
    } else {
        s::C_CUBE
    }
}

/// The start screen.
/// `extra`: more cards from the host (GitHub projects on Windows).
pub fn home(recents: &[Recent], theme_icon: &str, cloud: &CloudState, extra: &str) -> String {
    let mut out = String::new();
    out.push_str("<section class=\"screen\" data-screen=\"home\"><header class=\"top-bar medium\"><div class=\"row\">");
    out.push_str(&icon_btn("theme", theme_icon, tr!("Тема", "Theme"), ""));
    out.push_str(&icon_btn(
        "settings",
        s::SETTINGS,
        tr!("Настройки", "Settings"),
        "",
    ));
    out.push_str(&icon_btn(
        "about",
        s::INFO,
        tr!("О приложении", "About"),
        "",
    ));
    out.push_str("</div><div class=\"headline brand\">");
    out.push_str(crate::icons::LOGO);
    out.push_str("RobloxExplorer</div></header>");
    out.push_str("<div class=\"scroll\"><div class=\"home\"><div class=\"hero\">");
    let _ = write!(
        out,
        "<div class=\"art\">{}</div>",
        svg(s::ACCOUNT_TREE_FILL, "")
    );
    out.push_str(tr!(
        "<h2>Открыть место, модель или скрипт</h2>",
        "<h2>Open a place, model or script</h2>"
    ));
    out.push_str(tr!("<p>Иерархия Explorer, свойства объектов и редактор скриптов Luau — прямо на телефоне. Без 3D, только структура и код.</p>", "<p>The Explorer hierarchy, object properties and a Luau script editor — right on your phone. No 3D, just structure and code.</p>"));
    out.push_str("<div class=\"chips\"><span class=\"chip\">.rbxl</span><span class=\"chip\">.rbxm</span><span class=\"chip\">.rbxlx</span><span class=\"chip\">.rbxmx</span><span class=\"chip\">.lua</span><span class=\"chip\">.luau</span></div>");
    let _ = write!(out, "{}", trf!("<div class=\"actions\"><button class=\"btn filled large has-icon st\" data-act=\"pick\">{}Выбрать файл</button></div></div>", "<div class=\"actions\"><button class=\"btn filled large has-icon st\" data-act=\"pick\">{}Choose file</button></div></div>",
        icon(s::FOLDER_OPEN)
    ));
    out.push_str(&home_cloud_card(cloud));
    out.push_str(extra);
    if !recents.is_empty() {
        out.push_str(tr!(
            "<div class=\"section-title\">Недавние</div><div class=\"list card\">",
            "<div class=\"section-title\">Recent</div><div class=\"list card\">"
        ));
        for recent in recents {
            let _ = write!(
                out,
                "<button class=\"li two st\" data-act=\"recent\" data-id=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"trail\">{}</span></button>",
                esc(&recent.id),
                icon(file_icon(&recent.name)),
                esc(&recent.name),
                esc(&recent.detail),
                esc(&recent.when)
            );
        }
        out.push_str("</div>");
    } else {
        let _ = write!(out, "{}", trf!("<div class=\"list card\"><div class=\"li two\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">Совет</div><div class=\"sup\" style=\"white-space:normal\">Файл можно открыть и из файлового менеджера, Telegram или Диска: «Открыть с помощью» → RobloxExplorer.</div></span></div></div>", "<div class=\"list card\"><div class=\"li two\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">Tip</div><div class=\"sup\" style=\"white-space:normal\">You can also open a file from a file manager, Telegram or Drive: “Open with” → RobloxExplorer.</div></span></div></div>",
            icon(s::HISTORY)
        ));
    }
    out.push_str("</div></div></section>");
    out
}

/// The home screen's way into the Roblox account screen.
fn home_cloud_card(cloud: &CloudState) -> String {
    let (head, sup) = if !cloud.available {
        (
            tr!("Плейсы Roblox", "Roblox places").to_string(),
            tr!(
                "Доступно в приложениях для Android и Windows",
                "Available in the Android and Windows apps"
            )
            .to_string(),
        )
    } else if cloud.connected {
        let user = cloud.user_label();
        let mut places = plural(cloud.place_count(), "плейс", "плейса", "плейсов");
        if cloud.accounts.len() > 1 {
            places = format!(
                "{} · {places}",
                plural(cloud.accounts.len(), "аккаунт", "аккаунта", "аккаунтов")
            );
        }
        (
            if user.is_empty() {
                tr!("Мои плейсы в Roblox", "My Roblox places").to_string()
            } else {
                user
            },
            trf!(
                "Аккаунт подключён · {places}",
                "Account connected · {places}"
            ),
        )
    } else {
        (
            tr!("Мои плейсы в Roblox", "My Roblox places").to_string(),
            tr!(
                "Подключите аккаунт: открывайте, сохраняйте и публикуйте",
                "Connect an account: open, save and publish"
            )
            .to_string(),
        )
    };
    format!(
        "<div class=\"section-title\">Roblox</div><div class=\"list card\"><button class=\"li two st\" data-act=\"cloud\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"trail\">{}</span></button></div>",
        icon(if cloud.connected { s::CLOUD_FILL } else { s::CLOUD }),
        esc(&head),
        esc(&sup),
        icon(s::CHEVRON_RIGHT)
    )
}

/// Where API keys are made.
pub const CREDENTIALS_URL: &str = "https://create.roblox.com/dashboard/credentials";

/// The Roblox account screen: signing in when no account is stored (or
/// another is being added), the active account's places when one is.
pub fn cloud_screen(cloud: &CloudState, view: &CloudView) -> String {
    let mut out = String::from(
        "<section class=\"screen\" data-screen=\"cloud\"><header class=\"top-bar has-sub\">",
    );
    let adding = view.adding || !cloud.connected;
    out.push_str(&icon_btn(
        if view.adding {
            "cloud-add-cancel"
        } else {
            "cloud-back"
        },
        s::ARROW_BACK,
        tr!("Назад", "Back"),
        " on-surface",
    ));
    let subtitle = if view.adding {
        tr!("Новый аккаунт", "New account").to_string()
    } else if cloud.connected {
        cloud.user_label()
    } else {
        tr!("Вход", "Sign in").to_string()
    };
    let _ = write!(
        out,
        "<div class=\"titles\"><div class=\"title\">Roblox</div><div class=\"subtitle\">{}</div></div>",
        esc(&subtitle)
    );
    if cloud.connected && !adding {
        out.push_str(&icon_btn(
            "cloud-refresh",
            s::REFRESH,
            tr!("Обновить", "Refresh"),
            "",
        ));
        out.push_str(&icon_btn(
            "cloud-menu",
            s::MORE_VERT,
            tr!("Ещё", "More"),
            "",
        ));
    }
    out.push_str("</header>");
    if cloud.busy {
        out.push_str("<div class=\"progress\"><div></div></div>");
    }
    out.push_str("<div class=\"scroll\"><div class=\"home\">");
    if !cloud.error.is_empty() {
        let _ = write!(
            out,
            "<div class=\"banner error\">{}<span>{}</span></div>",
            icon(s::ERROR),
            esc(&cloud.error)
        );
    }
    if !cloud.available {
        let _ = write!(out, "{}", trf!("<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">Только в приложении для Android</div><div>Браузер не пускает страницу к серверам Roblox. Установите RobloxExplorer на телефон — там можно войти в аккаунт.</div></div>", "<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">Only in the Android app</div><div>The browser doesn't let the page reach Roblox servers. Install RobloxExplorer on your phone — you can sign in there.</div></div>",
            icon(s::CLOUD_OFF)
        ));
    } else if adding {
        out.push_str(&cloud_setup(cloud.busy, view.adding));
    } else {
        out.push_str(&account_bar(cloud));
        if cloud.is_cookie() {
            out.push_str(&cookie_places(cloud, view));
        } else {
            out.push_str(&cloud_places(cloud));
        }
    }
    out.push_str("</div></div></section>");
    out
}

/// The active account, tapped to switch or add one.
fn account_bar(cloud: &CloudState) -> String {
    let how = if cloud.is_cookie() && cloud.has_key {
        tr!("Вход в Roblox + API-ключ", "Roblox sign-in + API key").to_string()
    } else if cloud.is_cookie() {
        tr!("Вход в Roblox", "Roblox sign-in").to_string()
    } else if cloud.key_name.is_empty() {
        tr!("API-ключ", "API key").to_string()
    } else {
        trf!("API-ключ «{}»", "API key “{}”", cloud.key_name)
    };
    let others = cloud.accounts.len().saturating_sub(1);
    let sup = if others > 0 {
        trf!(
            "{how} · ещё {}",
            "{how} · {} more",
            plural(others, "аккаунт", "аккаунта", "аккаунтов")
        )
    } else {
        how
    };
    let label = cloud.user_label();
    format!(
        "<div class=\"list card\"><button class=\"li two st\" data-act=\"cloud-accounts\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"trail\">{}</span></button></div>",
        icon(s::ACCOUNT_CIRCLE),
        esc(if label.is_empty() { tr!("Аккаунт", "Account") } else { &label }),
        esc(&sup),
        icon(s::SWITCH_ACCOUNT)
    )
}

/// Signing in: through roblox.com (or a pasted cookie), or an API key.
fn cloud_setup(busy: bool, adding: bool) -> String {
    let mut out = String::new();
    let disabled = if busy { " disabled" } else { "" };
    let _ = write!(out, "{}", trf!("<div class=\"hero tonal\"><div class=\"art\">{}</div><h2>{}</h2><p>Открывайте свои плейсы — приватные, архивные, общие и плейсы групп, — правьте их и публикуйте обратно без компьютера.</p></div>", "<div class=\"hero tonal\"><div class=\"art\">{}</div><h2>{}</h2><p>Open your places — private, archived, shared and group places — edit them and publish them back without a computer.</p></div>",
        svg(s::CLOUD_FILL, ""),
        if adding { tr!("Ещё один аккаунт", "Another account") } else { tr!("Войдите в Roblox", "Sign in to Roblox") }
    ));
    let _ = write!(
        out,
        "<div class=\"actions-row\"><button class=\"btn filled large has-icon st\" data-act=\"cloud-login\"{disabled}>{}{}</button></div>",
        icon(s::LOGIN),
        if busy { tr!("Вхожу…", "Signing in…") } else { tr!("Войти через roblox.com", "Sign in with roblox.com") }
    );
    out.push_str(tr!("<p class=\"note\">Откроется обычная страница входа Roblox. Пароль вводится на ней и в приложение не попадает: оно берёт только cookie сеанса (.ROBLOSECURITY), шифрует его и хранит на этом телефоне. С этим cookie приложение видит все ваши плейсы и группы. Выйти можно в меню «Ещё», а сбросить все сеансы — в настройках безопасности Roblox.</p>", "<p class=\"note\">The regular Roblox sign-in page opens. You type your password there and it never reaches the app: the app only takes the session cookie (.ROBLOSECURITY), encrypts it and keeps it on this phone. With this cookie the app sees all your places and groups. Sign out in the “More” menu; reset all sessions in Roblox security settings.</p>"));

    out.push_str(tr!(
        "<details class=\"card more\"><summary>Вставить cookie вручную</summary>",
        "<details class=\"card more\"><summary>Paste the cookie manually</summary>"
    ));
    out.push_str(tr!("<p class=\"note\">Если вход на странице не получается: войдите на roblox.com в браузере компьютера, скопируйте значение cookie <b>.ROBLOSECURITY</b> (инструменты разработчика → Application → Cookies) и вставьте сюда. Никому не передавайте его — это доступ к аккаунту.</p>", "<p class=\"note\">If signing in on the page doesn't work: sign in at roblox.com in a desktop browser, copy the value of the <b>.ROBLOSECURITY</b> cookie (developer tools → Application → Cookies) and paste it here. Never share it — it gives access to your account.</p>"));
    let _ = write!(out, "{}", trf!("<label class=\"field\"><input id=\"cloud-cookie\" type=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"_|WARNING:-DO-NOT-SHARE-THIS…\"{disabled}><span class=\"lbl\">.ROBLOSECURITY</span></label><div class=\"actions-row\"><button class=\"btn tonal has-icon st\" data-act=\"cloud-connect-cookie\"{disabled}>{}Войти</button></div></details>", "<label class=\"field\"><input id=\"cloud-cookie\" type=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"_|WARNING:-DO-NOT-SHARE-THIS…\"{disabled}><span class=\"lbl\">.ROBLOSECURITY</span></label><div class=\"actions-row\"><button class=\"btn tonal has-icon st\" data-act=\"cloud-connect-cookie\"{disabled}>{}Sign in</button></div></details>",
        icon(s::LOGIN)
    ));

    out.push_str(tr!(
        "<details class=\"card more\"><summary>API-ключ Open Cloud</summary><ol>",
        "<details class=\"card more\"><summary>Open Cloud API key</summary><ol>"
    ));
    out.push_str(tr!("<li>Откройте <b>Creator Dashboard → Open Cloud → API Keys</b> и нажмите <b>Create API Key</b>.</li>", "<li>Open <b>Creator Dashboard → Open Cloud → API Keys</b> and tap <b>Create API Key</b>.</li>"));
    out.push_str(key_permissions_step());
    out.push_str(tr!(
        "<li>Нажмите <b>Save &amp; Generate key</b>, скопируйте ключ и вставьте его ниже.</li>",
        "<li>Tap <b>Save &amp; Generate key</b>, copy the key and paste it below.</li>"
    ));
    out.push_str("</ol>");
    let _ = write!(out, "{}", trf!("<button class=\"btn text has-icon st\" data-act=\"cloud-dashboard\">{}Открыть Creator Dashboard</button>", "<button class=\"btn text has-icon st\" data-act=\"cloud-dashboard\">{}Open Creator Dashboard</button>",
        icon(s::OPEN_IN_NEW)
    ));
    let _ = write!(out, "{}", trf!("<label class=\"field\"><input id=\"cloud-key\" type=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"Вставьте ключ\"{disabled}><span class=\"lbl\">API-ключ</span></label>", "<label class=\"field\"><input id=\"cloud-key\" type=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"Paste the key\"{disabled}><span class=\"lbl\">API key</span></label>"
    ));
    let _ = write!(
        out,
        "<div class=\"actions-row\"><button class=\"btn tonal has-icon st\" data-act=\"cloud-connect\"{disabled}>{}{}</button></div>",
        icon(s::KEY),
        if busy { tr!("Проверяю ключ…", "Checking the key…") } else { tr!("Подключить ключ", "Connect key") }
    );
    out.push_str(tr!("<p class=\"note\">Ключ не даёт доступа к остальному аккаунту и умеет «Сохранить» отдельно от «Опубликовать». Но Roblox не выдаёт ключу список игр: приложение находит только публичные игры ваши и ваших групп, остальные открываются по ID. Приватные, архивные и общие (Team Create) плейсы видны только при входе через roblox.com — <b>лучше войдите так и добавьте ключ к этому входу</b> (меню ⋮ на экране аккаунта): тогда видно всё, а сохранять можно без публикации.</p></details>", "<p class=\"note\">A key gives no access to the rest of the account and can “Save” separately from “Publish”. But Roblox gives a key no list of games: the app finds only public games of yours and your groups; others open by ID. Private, archived and shared (Team Create) places show only with a roblox.com sign-in — <b>better sign in that way and add the key to that sign-in</b> (⋮ menu on the account screen): then you see everything and can save without publishing.</p></details>"));
    out
}

/// The "Access Permissions" step of making a key: every game, both scopes.
fn key_permissions_step() -> &'static str {
    tr!("<li>В <b>Access Permissions</b> добавьте:<ul><li><b>universe-places</b> → <b>Write</b> — сохранение и публикация. <b>Выключите «Restrict by Experience»</b>: тогда ключ действует во всех ваших играх и играх групп, где у вас есть права, включая будущие (приватные и архивные тоже);</li><li><b>legacy-asset</b> → <b>Manage</b> — скачивание плейсов.</li></ul></li><li>В <b>Security</b> можно оставить пустой список IP или указать <b>0.0.0.0/0</b>; срок действия — по желанию.</li>", "<li>Under <b>Access Permissions</b> add:<ul><li><b>universe-places</b> → <b>Write</b> — saving and publishing. <b>Turn off “Restrict by Experience”</b>: the key then works in all your games and the games of groups where you have rights, future ones included (private and archived too);</li><li><b>legacy-asset</b> → <b>Manage</b> — downloading places.</li></ul></li><li>Under <b>Security</b> leave the IP list empty or enter <b>0.0.0.0/0</b>; an expiry date is up to you.</li>")
}

/// The body of "add an API key to this sign-in": how to make one, and the
/// field for it.
pub fn key_attach_body(user: &str) -> String {
    let mut out = String::new();
    let _ = write!(out, "{}", trf!("<p>Ключ добавится к входу <b>{}</b>: список плейсов останется прежним (со всеми приватными, архивными и общими), а «Сохранить в Roblox» начнёт сохранять без публикации. Ключ должен быть создан этим же аккаунтом.</p><ol>", "<p>The key is added to the <b>{}</b> sign-in: the place list stays as it is (with every private, archived and shared place), and “Save to Roblox” starts saving without publishing. The key must be made by this same account.</p><ol>", esc(user)));
    out.push_str(tr!(
        "<li><b>Creator Dashboard → Open Cloud → API Keys → Create API Key</b>.</li>",
        "<li><b>Creator Dashboard → Open Cloud → API Keys → Create API Key</b>.</li>"
    ));
    out.push_str(key_permissions_step());
    out.push_str(tr!(
        "<li><b>Save &amp; Generate key</b>, скопируйте ключ и вставьте ниже.</li></ol>",
        "<li><b>Save &amp; Generate key</b>, copy the key and paste it below.</li></ol>"
    ));
    let _ = write!(out, "{}", trf!("<button class=\"btn text has-icon st\" data-act=\"cloud-dashboard\">{}Открыть Creator Dashboard</button>", "<button class=\"btn text has-icon st\" data-act=\"cloud-dashboard\">{}Open Creator Dashboard</button>", icon(s::OPEN_IN_NEW)));
    out.push_str(tr!("<label class=\"field\"><input id=\"attach-key\" type=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"Вставьте ключ\"><span class=\"lbl\">API-ключ</span></label><p class=\"note\">Игры, которыми с вами поделились другие люди, ключ не охватывает — их можно только публиковать.</p>", "<label class=\"field\"><input id=\"attach-key\" type=\"password\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"Paste the key\"><span class=\"lbl\">API key</span></label><p class=\"note\">Games other people shared with you are beyond the key — those can only be published.</p>"));
    out.push_str("<div class=\"field-error\" id=\"v-error\" hidden></div>");
    out
}

/// A signed-in account: its places by section, and its groups.
fn cookie_places(cloud: &CloudState, view: &CloudView) -> String {
    let mut out = String::from("<div class=\"chip-row cloud-tabs\">");
    let count = |section: Section| match section {
        Section::Groups => cloud.groups.len(),
        _ => cloud.section(section).count(),
    };
    for (section, label, path) in [
        (Section::Own, tr!("Мои", "Mine"), s::PERSON),
        (Section::Shared, tr!("Общие", "Shared"), s::FOLDER_SHARED),
        (Section::Archived, tr!("Архив", "Archive"), s::ARCHIVE),
        (Section::Groups, tr!("Группы", "Groups"), s::GROUPS),
    ] {
        let on = view.section == section;
        let _ = write!(
            out,
            "<button class=\"chip st{}\" data-act=\"cloud-section\" data-key=\"{}\">{}{label} · {}</button>",
            if on { " selected" } else { "" },
            section.key(),
            icon(if on { s::CHECK } else { path }),
            count(section)
        );
    }
    out.push_str("</div>");
    match view.section {
        Section::Groups => match view
            .group
            .as_ref()
            .and_then(|id| cloud.groups.iter().find(|group| &group.id == id))
        {
            Some(group) => {
                let _ = write!(out, "{}", trf!("<div class=\"group-head\"><button class=\"btn text has-icon st\" data-act=\"cloud-group-back\">{}Группы</button><span>{}</span></div>", "<div class=\"group-head\"><button class=\"btn text has-icon st\" data-act=\"cloud-group-back\">{}Groups</button><span>{}</span></div>",
                    icon(s::ARROW_BACK),
                    esc(&group.name)
                ));
                if !group.loaded {
                    out.push_str(tr!(
                        "<div class=\"empty\"><div>Загружаю игры группы…</div></div>",
                        "<div class=\"empty\"><div>Loading the group's games…</div></div>"
                    ));
                } else if group.universes.is_empty() {
                    let _ = write!(
                        out,
                        "{}",
                        trf!("<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">В группе нет игр</div></div>", "<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">The group has no games</div></div>", icon(s::GROUPS))
                    );
                } else {
                    out.push_str(&universe_cards(group.universes.iter()));
                }
            }
            None => {
                if cloud.groups.is_empty() {
                    let _ = write!(
                        out,
                        "{}",
                        trf!("<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">Групп нет</div><div>Здесь появляются группы, где вам можно редактировать игры.</div></div>", "<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">No groups</div><div>Groups where you may edit games appear here.</div></div>", icon(s::GROUPS))
                    );
                } else {
                    out.push_str("<div class=\"list card\">");
                    for group in &cloud.groups {
                        let sup = if group.loaded {
                            plural(group.universes.len(), "игра", "игры", "игр")
                        } else {
                            format!("ID {}", group.id)
                        };
                        let _ = write!(
                            out,
                            "<button class=\"li two st\" data-act=\"cloud-group\" data-key=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"trail\">{}</span></button>",
                            esc(&group.id),
                            icon(s::GROUPS),
                            esc(&group.name),
                            esc(&sup),
                            icon(s::CHEVRON_RIGHT)
                        );
                    }
                    out.push_str("</div>");
                }
            }
        },
        section => {
            let list: Vec<&Universe> = cloud.section(section).collect();
            if list.is_empty() {
                let (title, text) = match section {
                    Section::Shared => (
                        tr!("Общих игр нет", "No shared games"),
                        tr!(
                            "Здесь игры, в которые вас добавили редактором (Team Create).",
                            "Games you were added to as an editor (Team Create) appear here."
                        ),
                    ),
                    Section::Archived => (
                        tr!("Архив пуст", "The archive is empty"),
                        tr!(
                            "Здесь игры, убранные в архив.",
                            "Archived games appear here."
                        ),
                    ),
                    _ => (
                        tr!("Игр пока нет", "No games yet"),
                        tr!(
                            "Создайте игру в Roblox Studio — она появится здесь.",
                            "Create a game in Roblox Studio — it will appear here."
                        ),
                    ),
                };
                let _ = write!(
                    out,
                    "<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">{title}</div><div>{text}</div></div>",
                    icon(s::ROCKET_LAUNCH)
                );
            } else {
                out.push_str(&universe_cards(list.into_iter()));
            }
        }
    }
    let _ = write!(out, "{}", trf!("<div class=\"actions-row\"><button class=\"btn outlined has-icon st\" data-act=\"cloud-add\">{}Открыть плейс по ID</button></div>", "<div class=\"actions-row\"><button class=\"btn outlined has-icon st\" data-act=\"cloud-add\">{}Open a place by ID</button></div>",
        icon(s::ADD)
    ));
    out
}

/// One card per experience, a row per place.
fn universe_cards<'a>(universes: impl Iterator<Item = &'a Universe>) -> String {
    let mut out = String::new();
    for universe in universes {
        let title = if universe.name.is_empty() {
            &universe.id
        } else {
            &universe.name
        };
        if universe.creator.is_empty() {
            let _ = write!(
                out,
                "<div class=\"section-title\">{}</div><div class=\"list card\">",
                esc(title)
            );
        } else {
            let _ = write!(
                out,
                "<div class=\"section-title\">{} <span class=\"muted\">· {}</span></div><div class=\"list card\">",
                esc(title),
                esc(&universe.creator)
            );
        }
        if universe.places.is_empty() {
            out.push_str(tr!("<div class=\"li\"><span class=\"txt\"><div class=\"sup\">Плейсы не найдены</div></span></div>", "<div class=\"li\"><span class=\"txt\"><div class=\"sup\">No places found</div></span></div>"));
        }
        for place in &universe.places {
            let detail = if place.root {
                trf!("Стартовый плейс · ID {}", "Start place · ID {}", place.id)
            } else {
                format!("ID {}", place.id)
            };
            let _ = write!(
                out,
                "<button class=\"li two st\" data-act=\"cloud-open\" data-u=\"{}\" data-p=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"trail\">{}</span></button>",
                esc(&universe.id),
                esc(&place.id),
                icon(s::C_PUBLIC),
                esc(if place.name.is_empty() { &place.id } else { &place.name }),
                esc(&detail),
                icon(s::CLOUD_DOWNLOAD)
            );
        }
        out.push_str("</div>");
    }
    out
}

/// An API key's experiences and their places.
fn cloud_places(cloud: &CloudState) -> String {
    let mut out = String::new();
    let mut missing = Vec::new();
    if !cloud.can_download {
        missing.push(tr!(
            "<b>legacy-asset → Manage</b> (без него плейсы не скачать)",
            "<b>legacy-asset → Manage</b> (needed to download places)"
        ));
    }
    if !cloud.can_publish {
        missing.push(tr!(
            "<b>universe-places → Write</b> (без него не сохранить и не опубликовать)",
            "<b>universe-places → Write</b> (needed to save and publish)"
        ));
    }
    if !missing.is_empty() {
        let _ = write!(out, "{}", trf!("<div class=\"banner\">{}<span>Ключу не хватает прав: {}. Добавьте их ключу в Creator Dashboard и нажмите «Обновить».</span></div>", "<div class=\"banner\">{}<span>The key lacks permissions: {}. Add them to the key in Creator Dashboard and tap “Refresh”.</span></div>",
            icon(s::INFO),
            missing.join(", ")
        ));
    }
    if cloud.universes.is_empty() {
        let _ = write!(out, "{}", trf!("<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">Игр пока не видно</div><div>Ключ не ограничен конкретными играми, или у вас их нет. Выберите игры в разрешении <b>universe-places</b> ключа — или добавьте плейс по его ID. Чтобы видеть все игры, архив, общие и групповые, войдите через roblox.com («Ещё» → «Добавить аккаунт»).</div><button class=\"btn tonal has-icon st\" data-act=\"cloud-add\">{}Добавить плейс по ID</button></div>", "<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">No games visible yet</div><div>The key isn't limited to specific games, or you have none. Pick games in the key's <b>universe-places</b> permission — or add a place by its ID. To see all games, including archived, shared and group ones, sign in with roblox.com (“More” → “Add account”).</div><button class=\"btn tonal has-icon st\" data-act=\"cloud-add\">{}Add a place by ID</button></div>",
            icon(s::ROCKET_LAUNCH),
            icon(s::ADD)
        ));
        return out;
    }
    out.push_str(&universe_cards(cloud.universes.iter()));
    let _ = write!(out, "{}", trf!("<div class=\"actions-row\"><button class=\"btn outlined has-icon st\" data-act=\"cloud-add\">{}Добавить плейс по ID</button></div>", "<div class=\"actions-row\"><button class=\"btn outlined has-icon st\" data-act=\"cloud-add\">{}Add a place by ID</button></div>",
        icon(s::ADD)
    ));
    out
}

/// The spinner shown while a file parses.
pub fn loading(name: &str) -> String {
    trf!("<section class=\"screen\"><div class=\"loading\"><svg class=\"spinner\" viewBox=\"0 0 48 48\"><circle cx=\"24\" cy=\"24\" r=\"20\"/></svg><div>Открываю {}…</div></div></section>", "<section class=\"screen\"><div class=\"loading\"><svg class=\"spinner\" viewBox=\"0 0 48 48\"><circle cx=\"24\" cy=\"24\" r=\"20\"/></svg><div>Opening {}…</div></div></section>",
        esc(name)
    )
}

/// Which tab of the document screen is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Tree,
    Scripts,
}

/// The title bar text of the document screen.
pub fn doc_titles(document: &Document) -> String {
    let dirty = if document.is_dirty() {
        "<span class=\"dirty-dot\"></span>"
    } else {
        ""
    };
    let kind = match (document.kind(), document.format()) {
        (_, Format::Script) if document.default_dialect() == crate::highlight::Dialect::Lua55 => {
            tr!("Скрипт Lua", "Lua script")
        }
        (_, Format::Script) => tr!("Скрипт Luau", "Luau script"),
        (Kind::Place, _) => tr!("Место", "Place"),
        (Kind::Model, _) => tr!("Модель", "Model"),
    };
    format!(
        "<div class=\"title\">{}{dirty}</div><div class=\"subtitle\">{kind} · {}</div>",
        esc(document.name()),
        plural(document.instance_count(), "объект", "объекта", "объектов")
    )
}

/// The document's top app bar: close, the titles, undo and redo of
/// object edits, save, the menu.
pub(crate) fn doc_bar(document: &Document) -> String {
    let mut out = String::new();
    out.push_str("<header class=\"top-bar has-sub\">");
    out.push_str(&icon_btn(
        "close-doc",
        s::ARROW_BACK,
        tr!("Закрыть", "Close"),
        " on-surface",
    ));
    let _ = write!(
        out,
        "<div class=\"titles\" id=\"doc-titles\">{}</div>",
        doc_titles(document)
    );
    let _ = write!(out, "{}", trf!("<button class=\"icon-btn st\" id=\"doc-undo\" data-act=\"doc-undo\" aria-label=\"Отменить\" title=\"Отменить\"{}>{}</button><button class=\"icon-btn st\" id=\"doc-redo\" data-act=\"doc-redo\" aria-label=\"Повторить\" title=\"Повторить\"{}>{}</button>", "<button class=\"icon-btn st\" id=\"doc-undo\" data-act=\"doc-undo\" aria-label=\"Undo\" title=\"Undo\"{}>{}</button><button class=\"icon-btn st\" id=\"doc-redo\" data-act=\"doc-redo\" aria-label=\"Redo\" title=\"Redo\"{}>{}</button>",
        if document.can_undo() { "" } else { " disabled" },
        icon(s::UNDO),
        if document.can_redo() { "" } else { " hidden" },
        icon(s::REDO)
    ));
    out.push_str(&icon_btn("save", s::SAVE, tr!("Сохранить", "Save"), ""));
    out.push_str(&icon_btn("doc-menu", s::MORE_VERT, tr!("Ещё", "More"), ""));
    out.push_str("</header>");
    out
}

/// The search field and the filter chips (filled in later) above the
/// tree or the script list.
pub(crate) fn doc_toolbar(tab: Tab, query: &str) -> String {
    let mut out = String::new();
    out.push_str("<div class=\"toolbar\" id=\"toolbar\">");
    let placeholder = match tab {
        Tab::Tree => tr!("Поиск по имени или классу", "Search by name or class"),
        Tab::Scripts => tr!("Поиск скрипта", "Find a script"),
    };
    let _ = write!(
        out,
        "<label class=\"search\">{}<input id=\"q\" type=\"search\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" enterkeyhint=\"search\" placeholder=\"{placeholder}\" value=\"{}\">",
        svg(s::SEARCH, "i lead-i"),
        esc(query)
    );
    let _ = write!(
        out,
        "<button class=\"icon-btn st\" data-act=\"clear-q\" id=\"clear-q\"{}>{}</button></label>",
        if query.is_empty() { " hidden" } else { "" },
        icon(s::CLOSE)
    );
    out.push_str("<div class=\"chip-row\" id=\"chips\"></div></div>");
    out
}

/// The document screen's frame; the rows and list are filled in by
/// [`tree_rows`] and [`script_list`].
pub fn document_screen(document: &Document, tab: Tab, query: &str, script_count: usize) -> String {
    let mut out = String::new();
    out.push_str("<section class=\"screen\" data-screen=\"doc\">");
    out.push_str(&doc_bar(document));
    out.push_str(&doc_toolbar(tab, query));
    match tab {
        Tab::Tree => {
            out.push_str(
                "<div class=\"tree\" id=\"tree\"><div class=\"spacer\" id=\"spacer\"></div></div>",
            );
            let _ = write!(out, "{}", trf!("<button class=\"fab doc-fab st\" data-act=\"doc-insert\" aria-label=\"Вставить объект\" title=\"Вставить объект\">{}</button>", "<button class=\"fab doc-fab st\" data-act=\"doc-insert\" aria-label=\"Insert object\" title=\"Insert object\">{}</button>",
                icon(s::ADD)
            ));
        }
        Tab::Scripts => out.push_str("<div class=\"scroll\" id=\"slist\"></div>"),
    }
    let (tree_active, scripts_active) = match tab {
        Tab::Tree => (" active", ""),
        Tab::Scripts => ("", " active"),
    };
    let _ = write!(out, "{}", trf!("<nav class=\"nav-bar\"><button class=\"nav-item{tree_active}\" data-act=\"tab-tree\"><span class=\"ind\">{}</span>Проводник</button>", "<nav class=\"nav-bar\"><button class=\"nav-item{tree_active}\" data-act=\"tab-tree\"><span class=\"ind\">{}</span>Explorer</button>",
        icon(if tab == Tab::Tree {
            s::ACCOUNT_TREE_FILL
        } else {
            s::ACCOUNT_TREE
        })
    ));
    let edited = document.edited_count();
    let badge = if edited > 0 {
        format!("<span class=\"badge\">{edited}</span>")
    } else {
        String::new()
    };
    let _ = write!(out, "{}", trf!("<button class=\"nav-item{scripts_active}\" data-act=\"tab-scripts\"><span class=\"ind\" id=\"scripts-ind\">{}{badge}</span>Скрипты · {}</button></nav></section>", "<button class=\"nav-item{scripts_active}\" data-act=\"tab-scripts\"><span class=\"ind\" id=\"scripts-ind\">{}{badge}</span>Scripts · {}</button></nav></section>",
        icon(if tab == Tab::Scripts {
            s::CODE_BLOCKS_FILL
        } else {
            s::CODE_BLOCKS
        }),
        group_digits(script_count)
    ));
    out
}

/// The filter chips under the search bar.
pub fn tree_chips(explorer: &Explorer) -> String {
    let mut out = String::new();
    let scripts = if explorer.scripts_only() {
        trf!(
            "<button class=\"chip selected st\" data-act=\"scripts-only\">{}Скрипты</button>",
            "<button class=\"chip selected st\" data-act=\"scripts-only\">{}Scripts</button>",
            icon(s::CHECK)
        )
    } else {
        tr!(
            "<button class=\"chip st\" data-act=\"scripts-only\">Скрипты</button>",
            "<button class=\"chip st\" data-act=\"scripts-only\">Scripts</button>"
        )
        .to_string()
    };
    out.push_str(&scripts);
    if !explorer.is_filtered() {
        let _ = write!(
            out,
            "{}",
            trf!(
                "<button class=\"chip st\" data-act=\"collapse-all\">{}Свернуть всё</button>",
                "<button class=\"chip st\" data-act=\"collapse-all\">{}Collapse all</button>",
                icon(s::UNFOLD_LESS)
            )
        );
    }
    let stat = if explorer.is_filtered() {
        match explorer.match_count() {
            0 => tr!("Ничего не найдено", "Nothing found").to_string(),
            n => format!(
                "{} · {}",
                plural(n, "совпадение", "совпадения", "совпадений"),
                plural(explorer.rows().len(), "строка", "строки", "строк")
            ),
        }
    } else {
        plural(explorer.rows().len(), "строка", "строки", "строк")
    };
    let _ = write!(out, "<span class=\"stat\">{stat}</span>");
    out
}

fn script_tag(kind: Option<ScriptKind>) -> &'static str {
    match kind {
        Some(ScriptKind::Server) => "<span class=\"tag server\">Server</span>",
        Some(ScriptKind::Client) => "<span class=\"tag client\">Client</span>",
        Some(ScriptKind::Module) => "<span class=\"tag module\">Module</span>",
        None => "",
    }
}

/// `name` with the part matching `query` (lowercase) marked.
fn marked_name(name: &str, query: &str) -> String {
    match find_folded(name, query) {
        Some((start, end)) => format!(
            "{}<mark>{}</mark>{}",
            esc(&name[..start]),
            esc(&name[start..end]),
            esc(&name[end..])
        ),
        None => esc(name),
    }
}

/// The tree rows `range` of `explorer`, absolutely positioned.
pub fn tree_rows(
    document: &Document,
    explorer: &Explorer,
    range: std::ops::Range<usize>,
    selected: Option<Ref>,
) -> String {
    let dom = document.dom();
    let rows = explorer.rows();
    let mut out = String::with_capacity(range.len() * 900);
    let start = range.start.min(rows.len());
    let end = range.end.min(rows.len());
    for (index, row) in rows[start..end]
        .iter()
        .enumerate()
        .map(|(i, row)| (i + start, row))
    {
        let row: &Row = row;
        let Some(instance) = dom.get(row.referent) else {
            continue;
        };
        let referent = row.referent.value();
        let class = instance.class();
        let (glyph, family) = class_icon(class);
        let sel = if selected == Some(row.referent) {
            " sel"
        } else {
            ""
        };
        let dim = if explorer.is_filtered() && !row.matched {
            " style=\"opacity:.62\""
        } else {
            ""
        };
        let _ = write!(
            out,
            "<div class=\"node st{sel}\" style=\"top:{}px\" data-act=\"row\" data-ref=\"{referent}\"><span class=\"pill\"></span><span class=\"guides\" style=\"width:{}px\"></span>",
            index as f64 * row_height(),
            u32::from(row.depth) * indent()
        );
        if row.has_children && !explorer.is_filtered() {
            let _ = write!(out, "{}", trf!("<button class=\"tw st{}\" data-act=\"twisty\" data-ref=\"{referent}\" aria-label=\"Развернуть\">{}</button>", "<button class=\"tw st{}\" data-act=\"twisty\" data-ref=\"{referent}\" aria-label=\"Expand\">{}</button>",
                if row.expanded { " open" } else { "" },
                icon_sm(s::CHEVRON_RIGHT)
            ));
        } else if row.has_children {
            let _ = write!(
                out,
                "<span class=\"tw{}\">{}</span>",
                if row.expanded { " open" } else { "" },
                icon_sm(s::CHEVRON_RIGHT)
            );
        } else {
            out.push_str("<span class=\"tw leaf\"></span>");
        }
        let _ = write!(
            out,
            "<span class=\"ic {}\"{dim}>{}</span><span class=\"nm\"{dim}><span class=\"n\">{}</span>",
            family.css(),
            icon(glyph),
            marked_name(instance.name(), explorer.query())
        );
        if !crate::document::is_script_class(class)
            && !crate::explorer::services::is_known_service(class)
            && instance.name() != class
        {
            let _ = write!(out, "<span class=\"c\">{}</span>", esc(class));
        }
        if document.is_edited(row.referent) {
            out.push_str("<span class=\"tag edited\"></span>");
        }
        out.push_str("</span>");
        out.push_str(script_tag(script_kind(dom, row.referent)));
        let _ = write!(out, "{}", trf!("<button class=\"info st\" data-act=\"info\" data-ref=\"{referent}\" aria-label=\"Свойства\">{}</button></div>", "<button class=\"info st\" data-act=\"info\" data-ref=\"{referent}\" aria-label=\"Properties\">{}</button></div>",
            icon_sm(s::INFO)
        ));
    }
    out
}

/// Chips of the Scripts tab.
pub fn script_chips(edited_only: bool, shown: usize, total: usize) -> String {
    let edited = if edited_only {
        trf!(
            "<button class=\"chip selected st\" data-act=\"edited-only\">{}Изменённые</button>",
            "<button class=\"chip selected st\" data-act=\"edited-only\">{}Edited</button>",
            icon(s::CHECK)
        )
    } else {
        tr!(
            "<button class=\"chip st\" data-act=\"edited-only\">Изменённые</button>",
            "<button class=\"chip st\" data-act=\"edited-only\">Edited</button>"
        )
        .to_string()
    };
    let stat = if shown == total {
        plural(total, "скрипт", "скрипта", "скриптов")
    } else {
        trf!(
            "{} из {}",
            "{} of {}",
            group_digits(shown),
            group_digits(total)
        )
    };
    format!("{edited}<span class=\"stat\">{stat}</span>")
}

/// The Scripts tab's list.
pub fn script_list(document: &Document, scripts: &[Ref], query: &str) -> String {
    let dom = document.dom();
    if scripts.is_empty() {
        let (title, text) = if query.is_empty() {
            (
                tr!("Скриптов нет", "No scripts"),
                tr!(
                    "В этом файле нет Script, LocalScript или ModuleScript.",
                    "This file has no Script, LocalScript or ModuleScript."
                ),
            )
        } else {
            (
                tr!("Ничего не найдено", "Nothing found"),
                tr!("Попробуйте другое имя.", "Try another name."),
            )
        };
        return format!(
            "<div class=\"empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">{title}</div><div>{text}</div></div>",
            icon(s::CODE_BLOCKS)
        );
    }
    let mut out = String::from("<div class=\"list\" style=\"padding:4px 0 16px\">");
    for referent in scripts {
        let Some(instance) = dom.get(*referent) else {
            continue;
        };
        let (glyph, family) = class_icon(instance.class());
        let mut path = path_names(dom, *referent);
        path.pop();
        let lines = document
            .source(*referent)
            .map(|text| crate::textops::line_count(&text))
            .unwrap_or(0);
        let edited = if document.is_edited(*referent) {
            tr!(
                "<span class=\"tag edited\">изменён</span>",
                "<span class=\"tag edited\">edited</span>"
            )
        } else {
            ""
        };
        let _ = write!(
            out,
            "<button class=\"li two st\" data-act=\"open-script\" data-ref=\"{}\"><span class=\"lead {}\">{}</span><span class=\"txt\"><div class=\"head\" style=\"display:flex;gap:8px;align-items:center\"><span style=\"overflow:hidden;text-overflow:ellipsis\">{}</span>{edited}</div><div class=\"sup\">{} · {}</div></span>{}</button>",
            referent.value(),
            family.css(),
            icon(glyph),
            marked_name(instance.name(), query),
            esc(&path.join(" › ")),
            plural(lines, "строка", "строки", "строк"),
            script_tag(script_kind(dom, *referent))
        );
    }
    out.push_str("</div>");
    out
}

/// Scripts matching `query` (lowercase), edited ones only if asked.
pub fn filter_scripts(
    document: &Document,
    scripts: &[Ref],
    query: &str,
    edited_only: bool,
) -> Vec<Ref> {
    let dom = document.dom();
    scripts
        .iter()
        .copied()
        .filter(|referent| !edited_only || document.is_edited(*referent))
        .filter(|referent| {
            query.is_empty()
                || dom
                    .get(*referent)
                    .is_some_and(|instance| find_folded(instance.name(), query).is_some())
        })
        .collect()
}

/// The Properties bottom sheet of `referent`.
/// `clipboard` names what a paste would add, if anything is copied.
pub fn sheet(document: &Document, referent: Ref, clipboard: Option<&str>) -> String {
    if document.dom().get(referent).is_none() {
        return String::new();
    }
    format!(
        "<div class=\"scrim\" data-act=\"close-sheet\"></div><div class=\"sheet\" id=\"sheet\"><div class=\"handle\"></div>{}</div>",
        sheet_content(document, referent, clipboard, false)
    )
}

/// The Properties panel of `referent` on the desktop layout: the sheet's
/// content, at the right of the window instead of over it.
pub fn props_panel(document: &Document, referent: Ref, clipboard: Option<&str>) -> String {
    format!(
        "<div class=\"sheet panel\" id=\"panel\">{}</div>",
        sheet_content(document, referent, clipboard, true)
    )
}

/// The sheet's head and scrolling body. `panel`: shown beside the tree
/// (no close button, no "open script": the script is already open).
fn sheet_content(
    document: &Document,
    referent: Ref,
    clipboard: Option<&str>,
    panel: bool,
) -> String {
    let dom: &WeakDom = document.dom();
    let Some(instance) = dom.get(referent) else {
        return String::new();
    };
    let (glyph, family) = class_icon(instance.class());
    let mut out = String::new();
    let _ = write!(
        out,
        "<div class=\"sheet-head\"><span class=\"ic {}\">{}</span><div class=\"txt\"><div class=\"ttl\">{}</div><div class=\"sub\">{}</div></div>{}</div>",
        family.css(),
        icon(glyph),
        esc(instance.name()),
        esc(instance.class()),
        if panel {
            String::new()
        } else {
            icon_btn("close-sheet", s::CLOSE, tr!("Закрыть", "Close"), "")
        }
    );
    out.push_str("<div class=\"body\"><div class=\"path\">");
    let path = path_names(dom, referent);
    for (index, name) in path.iter().enumerate() {
        if index > 0 {
            out.push_str(&svg(s::CHEVRON_RIGHT, "i"));
        }
        let _ = write!(out, "<span>{}</span>", esc(name));
    }
    out.push_str("</div>");
    let is_script = script_kind(dom, referent).is_some();
    let children = instance.children().len();
    out.push_str("<div class=\"actions\">");
    if is_script && !panel {
        let _ = write!(out, "{}", trf!("<button class=\"btn filled has-icon st\" data-act=\"open-script\" data-ref=\"{}\">{}Открыть скрипт</button>", "<button class=\"btn filled has-icon st\" data-act=\"open-script\" data-ref=\"{}\">{}Open script</button>",
            referent.value(),
            icon(s::CODE)
        ));
    }
    let _ = write!(out, "{}", trf!("<button class=\"btn tonal has-icon st\" data-act=\"reveal\" data-ref=\"{}\">{}Показать в дереве</button>", "<button class=\"btn tonal has-icon st\" data-act=\"reveal\" data-ref=\"{}\">{}Show in tree</button>",
        referent.value(),
        icon(s::ACCOUNT_TREE)
    ));
    let _ = write!(out, "{}", trf!("<button class=\"btn text has-icon st\" data-act=\"copy-path\" data-ref=\"{}\">{}Путь</button>", "<button class=\"btn text has-icon st\" data-act=\"copy-path\" data-ref=\"{}\">{}Path</button>",
        referent.value(),
        icon(s::CONTENT_COPY)
    ));
    out.push_str("</div>");
    if children > 0 {
        let _ = write!(
            out,
            "<div class=\"path\" style=\"padding-top:0\">{}</div>",
            plural(
                children,
                "дочерний объект",
                "дочерних объекта",
                "дочерних объектов"
            )
        );
    }
    out.push_str(&crate::edit_ui::sheet_actions(
        document, referent, clipboard,
    ));
    let r = referent.value();
    for group in props::sheet(dom, referent) {
        let _ = write!(
            out,
            "<div class=\"group\"><div class=\"gh\">{}</div><div class=\"gb\">",
            esc(&group.title)
        );
        for property in group.properties {
            out.push_str(&property_row(r, &property, "prop"));
        }
        out.push_str("</div></div>");
    }
    out.push_str(&crate::edit_ui::attributes_group(dom, referent));
    out.push_str(&crate::edit_ui::tags_group(dom, referent));
    out.push_str("</div>");
    out
}

/// One row of the sheet; tapping it edits the property when it can be.
pub(crate) fn property_row(referent: u32, property: &props::Property, act: &str) -> String {
    let mut out = String::new();
    let editable = property.edit != props::Edit::None;
    let class = format!(
        "prop{}{}",
        if editable { " ed st" } else { "" },
        if property.stored { "" } else { " def" }
    );
    if editable {
        let act = if property.edit == props::Edit::Bool {
            format!("{act}-bool")
        } else {
            act.to_string()
        };
        let _ = write!(
            out,
            "<div class=\"{class}\" data-act=\"{act}\" data-ref=\"{referent}\" data-key=\"{}\">",
            esc(&property.key)
        );
    } else {
        let _ = write!(out, "<div class=\"{class}\">");
    }
    let _ = write!(out, "<span class=\"k\">{}</span>", esc(&property.name));
    match &property.value {
        Value::Text(text) => {
            let _ = write!(out, "<span class=\"v\">{}</span>", esc(text));
        }
        Value::Mono(text) => {
            let _ = write!(out, "<span class=\"v mono\">{}</span>", esc(text));
        }
        Value::Bool(on) => {
            let _ = write!(
                out,
                "<span class=\"v\"><span class=\"bool{}\">{}{}</span></span>",
                if *on { " on" } else { "" },
                icon(if *on { s::CHECK } else { s::CLOSE }),
                on
            );
        }
        Value::Color(rgb, text) => {
            let _ = write!(
                out,
                "<span class=\"v\"><span class=\"sw\" style=\"background:rgb({},{},{})\"></span>{}</span>",
                rgb[0],
                rgb[1],
                rgb[2],
                esc(text)
            );
        }
        Value::Ref(target, text) => match target {
            Some(target) => {
                let _ = write!(
                    out,
                    "<span class=\"v\"><button class=\"btn text st\" style=\"height:28px;padding:0 8px;margin:-4px -8px\" data-act=\"info\" data-ref=\"{}\">{}</button></span>",
                    target.value(),
                    esc(text)
                );
            }
            None => {
                let _ = write!(out, "<span class=\"v\">{}</span>", esc(text));
            }
        },
    }
    if editable && property.edit != props::Edit::Bool {
        out.push_str(&icon_sm(s::EDIT));
    }
    out.push_str("</div>");
    out
}

/// The editor's find and replace bar (hidden until opened).
pub(crate) fn find_bar() -> String {
    let mut out = String::new();
    let _ = write!(out, "{}", trf!("<div class=\"find\" id=\"find\" hidden><div class=\"fr\"><input id=\"fq\" placeholder=\"Найти\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" enterkeyhint=\"next\"><span class=\"cnt\" id=\"fcnt\"></span>{}{}{}{}</div>", "<div class=\"find\" id=\"find\" hidden><div class=\"fr\"><input id=\"fq\" placeholder=\"Find\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" enterkeyhint=\"next\"><span class=\"cnt\" id=\"fcnt\"></span>{}{}{}{}</div>",
        icon_btn("find-case", s::MATCH_CASE, tr!("Учитывать регистр", "Match case"), "\" id=\"b-case"),
        icon_btn("find-prev", s::ARROW_UP, tr!("Предыдущее", "Previous"), ""),
        icon_btn("find-next", s::ARROW_DOWN, tr!("Следующее", "Next"), ""),
        icon_btn("find-close", s::CLOSE, tr!("Закрыть", "Close"), "")
    ));
    out.push_str(tr!("<div class=\"fr\"><input id=\"fr\" placeholder=\"Заменить на\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\"><button class=\"btn text st\" data-act=\"replace-one\">Заменить</button><button class=\"btn text st\" data-act=\"replace-all\">Все</button></div></div>", "<div class=\"fr\"><input id=\"fr\" placeholder=\"Replace with\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\"><button class=\"btn text st\" data-act=\"replace-one\">Replace</button><button class=\"btn text st\" data-act=\"replace-all\">All</button></div></div>"));
    out
}

/// The scrolling code: line numbers, the highlighted lines and the
/// textarea over them. `popup`: the suggestions show as a list at the
/// caret (desktop) rather than as a strip under the code.
pub(crate) fn code_box(popup: bool) -> String {
    let popup = if popup {
        tr!("<div class=\"suggest pop\" id=\"suggest\" role=\"listbox\" aria-label=\"Подсказки\" hidden></div>", "<div class=\"suggest pop\" id=\"suggest\" role=\"listbox\" aria-label=\"Suggestions\" hidden></div>")
    } else {
        ""
    };
    format!(
        "<div class=\"code\" id=\"code\"><div class=\"code-inner\" id=\"code-inner\"><div class=\"gutter\" id=\"gutter\"></div><div class=\"text-area\" id=\"text-area\"><div class=\"cur-line\" id=\"cur-line\"></div><div class=\"marks\" id=\"marks\"></div><div class=\"diags\" id=\"diags\"></div><pre class=\"hl\" id=\"hl\"></pre><textarea class=\"ta\" id=\"ta\" spellcheck=\"false\" autocomplete=\"off\" autocorrect=\"off\" autocapitalize=\"off\" wrap=\"off\" aria-label=\"{}\"></textarea><div class=\"dtip\" id=\"dtip\" hidden></div>{popup}</div></div></div>",
        tr!("Код скрипта", "Script code")
    )
}

/// The editor's title (the script's name, with the unsaved dot) and its
/// kind and path; redrawn on its own when the script is renamed or moved.
pub fn editor_titles(document: &Document, referent: Ref) -> String {
    let dom = document.dom();
    let name = dom
        .get(referent)
        .map(|instance| instance.name().to_string())
        .unwrap_or_default();
    let mut path = path_names(dom, referent);
    path.pop();
    format!(
        "<div class=\"title\">{}<span class=\"dirty-dot\" id=\"ed-dirty\"{}></span></div><div class=\"subtitle\">{}</div>",
        esc(&name),
        if document.is_edited(referent) { "" } else { " hidden" },
        if path.is_empty() {
            script_tag_text(script_kind(dom, referent)).to_string()
        } else {
            format!(
                "{} · {}",
                script_tag_text(script_kind(dom, referent)),
                esc(&path.join(" › "))
            )
        }
    )
}

/// The script editor's frame; the lines are drawn by [`code_lines`].
pub fn editor_screen(document: &Document, referent: Ref) -> String {
    let mut out = String::new();
    out.push_str(
        "<section class=\"screen\" data-screen=\"editor\"><header class=\"top-bar has-sub\">",
    );
    out.push_str(&icon_btn(
        "close-editor",
        s::ARROW_BACK,
        tr!("Назад", "Back"),
        " on-surface",
    ));
    let _ = write!(
        out,
        "<div class=\"titles\" id=\"ed-titles\">{}</div>",
        editor_titles(document, referent)
    );
    // What the type checker found: tap for the list.
    let _ = write!(
        out,
        "<button class=\"diag-chip st\" id=\"ed-diag\" data-act=\"problems\" aria-label=\"{}\" hidden></button>",
        tr!("Проблемы", "Problems")
    );
    out.push_str(&icon_btn(
        "undo",
        s::UNDO,
        tr!("Отменить", "Undo"),
        "\" id=\"b-undo",
    ));
    out.push_str(&icon_btn(
        "redo",
        s::REDO,
        tr!("Повторить", "Redo"),
        "\" id=\"b-redo",
    ));
    out.push_str(&icon_btn(
        "find",
        s::SEARCH,
        tr!("Найти", "Find"),
        "\" id=\"b-find",
    ));
    out.push_str(&icon_btn(
        "editor-menu",
        s::MORE_VERT,
        tr!("Ещё", "More"),
        "",
    ));
    out.push_str("</header>");
    out.push_str(&find_bar());
    out.push_str("<div class=\"editor\">");
    out.push_str(&code_box(false));
    out.push_str(tr!("<div class=\"suggest\" id=\"suggest\" role=\"listbox\" aria-label=\"Подсказки\" hidden></div>", "<div class=\"suggest\" id=\"suggest\" role=\"listbox\" aria-label=\"Suggestions\" hidden></div>"));
    out.push_str("<div class=\"keys\" id=\"keys\">");
    let keys: [(&str, &str, &str, &str); 6] = [
        (
            "tab",
            s::KEYBOARD_TAB,
            " accent wide",
            tr!("Отступ", "Indent"),
        ),
        ("left", s::ARROW_LEFT, "", tr!("Влево", "Left")),
        ("right", s::ARROW_RIGHT, "", tr!("Вправо", "Right")),
        // Selecting more than a screen: mark the start, scroll, tap the
        // end, mark again; then copy (the whole script when nothing is
        // selected). The copy takes the editor's text, not the screen's.
        (
            "mark",
            s::TEXT_SELECT_START,
            "",
            tr!("Начало / конец выделения", "Selection start / end"),
        ),
        ("all", s::SELECT_ALL, "", tr!("Выделить всё", "Select all")),
        ("copy", s::CONTENT_COPY, "", tr!("Копировать", "Copy")),
    ];
    for (key, path, class, label) in keys {
        let _ = write!(
            out,
            "<button class=\"key{class}\" id=\"k-{key}\" data-act=\"key\" data-key=\"{key}\" aria-label=\"{label}\" title=\"{label}\">{}</button>",
            icon(path)
        );
    }
    for text in [
        "(", ")", "{", "}", "[", "]", "\"", "=", ".", ":", ",", "-", "#", "_", "~", "<", ">", "+",
        "*", "/", "%", "^", "`", "'",
    ] {
        let _ = write!(
            out,
            "<button class=\"key\" data-act=\"key\" data-insert=\"{0}\">{0}</button>",
            esc(text)
        );
    }
    out.push_str("</div></div></section>");
    out
}

/// At most this many chips in the strip (an empty prefix after `Enum.`
/// matches hundreds; typing narrows it).
const SUGGESTION_CHIPS: usize = 120;

/// The autocomplete strip above the key row: one chip per suggestion,
/// the typed part of each in bold; `selected` is what Tab takes.
pub fn suggestions(completion: &Completion, selected: usize) -> String {
    let mut out = String::new();
    let prefix_length = completion.prefix.len();
    for (index, item) in completion.items.iter().take(SUGGESTION_CHIPS).enumerate() {
        let (icon_path, class) = match item.kind {
            SuggestionKind::Keyword => (s::K_KEYWORD, "kw"),
            SuggestionKind::Variable => (s::K_VARIABLE, "var"),
            SuggestionKind::Library => (s::K_LIBRARY, "lib"),
            SuggestionKind::Function => (s::K_FUNCTION, "fn"),
            SuggestionKind::Property => (s::K_PROPERTY, "prop"),
            SuggestionKind::Event => (s::K_EVENT, "ev"),
            SuggestionKind::Class => (s::K_CLASS, "cls"),
            SuggestionKind::Enum => (s::K_ENUM, "enum"),
            SuggestionKind::Object => (crate::icons::class_icon(&item.detail).0, "obj"),
        };
        let label = &item.label;
        let matched = prefix_length > 0
            && label.len() >= prefix_length
            && label.is_char_boundary(prefix_length)
            && label[..prefix_length].eq_ignore_ascii_case(&completion.prefix);
        let label_html = if matched {
            format!(
                "<b>{}</b>{}",
                esc(&label[..prefix_length]),
                esc(&label[prefix_length..])
            )
        } else {
            esc(label)
        };
        let detail = if item.detail.is_empty() {
            String::new()
        } else {
            format!("<span class=\"sd\">{}</span>", esc(&item.detail))
        };
        let _ = write!(
            out,
            "<button class=\"sg k-{class}{}\" data-act=\"complete\" data-i=\"{index}\" role=\"option\" title=\"{}\">{}<span class=\"sl\">{label_html}</span>{detail}</button>",
            if index == selected { " on" } else { "" },
            esc(format!("{label} {}", item.detail).trim_end()),
            svg(icon_path, "i sk")
        );
    }
    out
}

fn script_tag_text(kind: Option<ScriptKind>) -> &'static str {
    match kind {
        Some(ScriptKind::Server) => "Script",
        Some(ScriptKind::Client) => "LocalScript",
        Some(ScriptKind::Module) => "ModuleScript",
        None => "",
    }
}

/// The gutter numbers and highlighted lines `range` of the script, given
/// its line starts and the lexer state at each line.
pub fn code_lines(
    text: &str,
    starts: &[usize],
    states: &[State],
    range: std::ops::Range<usize>,
    current: usize,
) -> (String, String) {
    let mut gutter = String::new();
    let mut code = String::new();
    let end = range.end.min(starts.len());
    for line in range.start.min(end)..end {
        let _ = write!(
            gutter,
            "<div class=\"ln{}\">{}</div>",
            if line == current { " cur" } else { "" },
            line + 1
        );
        code.push_str("<div class=\"l\">");
        let body = crate::textops::line_text(text, starts, line);
        let state = states.get(line).copied().unwrap_or_default();
        if body.is_empty() {
            code.push(' ');
        } else {
            render_line(body, state, &mut code);
        }
        code.push_str("</div>");
    }
    (gutter, code)
}

/// A modal dialog. `actions` are `(data-act, label, class)`.
pub fn dialog(
    icon_path: Option<&str>,
    title: &str,
    body: &str,
    actions: &[(&str, &str, &str)],
) -> String {
    let mut out = String::from("<div class=\"scrim\" data-act=\"dismiss\"></div><div class=\"dialog-wrap\"><div class=\"dialog\" role=\"dialog\">");
    if let Some(path) = icon_path {
        let _ = write!(out, "<div class=\"d-icon\">{}</div>", icon(path));
    }
    let _ = write!(
        out,
        "<div class=\"d-title\">{}</div><div class=\"d-text\">{body}</div><div class=\"d-actions\">",
        esc(title)
    );
    for (act, label, class) in actions {
        let _ = write!(
            out,
            "<button class=\"btn {class} st\" data-act=\"{act}\">{}</button>",
            esc(label)
        );
    }
    out.push_str("</div></div></div>");
    out
}

/// A menu item: `(data-act, icon, label, trailing text)`.
pub type MenuItem<'a> = (&'a str, &'a str, &'a str, &'a str);

/// A dropdown menu anchored at the top right, below the app bar.
pub fn menu(items: &[Option<MenuItem<'_>>], top: f64) -> String {
    let mut out = format!(
        "<div class=\"menu-catcher\" data-act=\"dismiss\"></div><div class=\"menu\" style=\"top:{top}px;right:8px;max-height:calc(100dvh - {}px)\">",
        top + 8.0
    );
    for item in items {
        match item {
            Some((act, path, label, trailing)) => {
                let _ = write!(
                    out,
                    "<button class=\"mi st\" data-act=\"{act}\">{}<span>{}</span><span class=\"tr\">{}</span></button>",
                    icon(path),
                    esc(label),
                    esc(trailing)
                );
            }
            None => out.push_str("<div class=\"sep\"></div>"),
        }
    }
    out.push_str("</div>");
    out
}

/// A snackbar, optionally with an action button.
pub fn snackbar(message: &str, action: Option<(&str, &str)>) -> String {
    let mut out = format!(
        "<div class=\"snackbar\" role=\"status\"><span class=\"msg\">{}</span>",
        esc(message)
    );
    if let Some((act, label)) = action {
        let _ = write!(
            out,
            "<button class=\"btn text st\" data-act=\"{act}\">{}</button>",
            esc(label)
        );
    }
    out.push_str("</div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Document {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/tests/FPS.rbxm"
        ))
        .unwrap();
        Document::open("FPS.rbxm", &bytes).unwrap()
    }

    #[test]
    fn cloud_screens_render() {
        let browser = CloudState::default();
        assert!(home(&[], s::CONTRAST, &browser, "")
            .contains("Доступно в приложениях для Android и Windows"));
        let view = CloudView::default();
        assert!(cloud_screen(&browser, &view).contains("Только в приложении для Android"));

        let setup = CloudState::parse(r#"{"available":true}"#);
        let html = cloud_screen(&setup, &view);
        assert!(html.contains("id=\"cloud-key\"") && html.contains("data-act=\"cloud-connect\""));
        assert!(html.contains("cloud-login") && html.contains("id=\"cloud-cookie\""));
        assert!(!html.contains("cloud-refresh"));

        let connected = CloudState::parse(
            r#"{"available":true,"connected":true,"canDownload":true,
                "user":{"id":"1","name":"me","displayName":"Me <3"},
                "universes":[{"id":"10","name":"Obby & Co","places":[{"id":"20","name":"Lobby","root":true}]}]}"#,
        );
        let html = cloud_screen(&connected, &view);
        assert!(html.contains("data-u=\"10\" data-p=\"20\""));
        assert!(html.contains("cloud-accounts"));
        assert!(html.contains("Obby &amp; Co") && html.contains("Me &lt;3 (@me)"));
        assert!(html.contains("Стартовый плейс · ID 20"));
        // The key cannot publish: say which permission is missing.
        assert!(html.contains("universe-places → Write"));
        assert!(home(&[], s::CONTRAST, &connected, "").contains("Аккаунт подключён · 1 плейс"));
        // Adding another account shows the sign-in again.
        let adding = CloudView {
            adding: true,
            ..CloudView::default()
        };
        assert!(cloud_screen(&connected, &adding).contains("Ещё один аккаунт"));

        let cookie = CloudState::parse(
            r#"{"available":true,"connected":true,"kind":"cookie",
                "accounts":[{"id":"a","kind":"cookie","label":"@me","active":true},{"id":"b","kind":"key","label":"@alt"}],
                "user":{"id":"1","name":"me"},
                "universes":[{"id":"1","name":"Mine","section":"own","places":[{"id":"11","root":true}]},
                             {"id":"2","name":"Theirs","section":"shared","creator":"Friend","places":[{"id":"22"}]}],
                "groups":[{"id":"9","name":"Studio","loaded":true,"universes":[{"id":"4","name":"Group game","places":[{"id":"44"}]}]}]}"#,
        );
        let html = cloud_screen(&cookie, &view);
        assert!(html.contains("Mine") && !html.contains("Theirs"));
        assert!(html.contains("Общие · 1") && html.contains("Группы · 1"));
        assert!(html.contains("ещё 1 аккаунт"));
        let shared = CloudView {
            section: Section::Shared,
            ..CloudView::default()
        };
        let html = cloud_screen(&cookie, &shared);
        assert!(html.contains("Theirs") && html.contains("Friend"));
        let groups = CloudView {
            section: Section::Groups,
            ..CloudView::default()
        };
        assert!(cloud_screen(&cookie, &groups).contains("data-act=\"cloud-group\" data-key=\"9\""));
        let group = CloudView {
            section: Section::Groups,
            group: Some("9".into()),
            ..CloudView::default()
        };
        assert!(cloud_screen(&cookie, &group).contains("data-u=\"4\" data-p=\"44\""));
    }

    #[test]
    fn screens_render() {
        let document = document();
        let explorer = Explorer::new(document.dom());
        let html = document_screen(&document, Tab::Tree, "", 3);
        assert!(html.contains("FPS.rbxm"));
        let rows = tree_rows(&document, &explorer, 0..50, None);
        assert!(rows.contains("class=\"node st"));
        let scripts = crate::explorer::all_scripts(document.dom());
        assert!(!scripts.is_empty());
        let list = script_list(&document, &scripts, "");
        assert!(list.contains("open-script"));
        let first = scripts[0];
        let html = sheet(&document, first, Some("«Part»"));
        assert!(html.contains("Открыть скрипт"));
        assert!(html.contains("data-act=\"paste\"") && html.contains("data-act=\"del\""));
        assert!(html.contains("attr-add") && html.contains("tag-add"));
        assert!(html.contains("data-act=\"prop\" data-ref"));
        assert!(editor_screen(&document, first).contains("id=\"ta\""));
        let text = document.source(first).unwrap();
        let starts = crate::textops::line_starts(&text);
        let states = crate::highlight::line_states(&text);
        let (gutter, code) = code_lines(&text, &starts, &states, 0..10, 0);
        assert!(gutter.contains("ln cur"));
        assert_eq!(code.matches("class=\"l\"").count(), 10.min(starts.len()));
    }

    #[test]
    fn names_are_escaped_and_marked() {
        assert_eq!(
            marked_name("<Kill>Brick", "kill"),
            "&lt;<mark>Kill</mark>&gt;Brick"
        );
        assert_eq!(esc("a\"b&"), "a&quot;b&amp;");
    }
}
