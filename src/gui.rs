use crate::{
    core::*,
    panel::*,
    profile::{self, Info},
};
use chrono::{DateTime, Local};
use eframe::egui::{self as e, *};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
const BG: Color32 = Color32::from_rgb(24, 26, 30);
const TILE: Color32 = Color32::from_rgb(35, 38, 44);
const LINE: Color32 = Color32::from_rgb(57, 61, 68);
const TXT: Color32 = Color32::from_rgb(246, 247, 250);
const DIM: Color32 = Color32::from_rgb(175, 182, 194);
const MINT: Color32 = Color32::from_rgb(129, 231, 178);
const BLUE: Color32 = Color32::from_rgb(157, 194, 255);
const WARN: Color32 = Color32::from_rgb(255, 165, 146);
pub fn run() -> eframe::Result<()> {
    let settings = match AppSettings::load() {
        Ok(x) => x,
        Err(_) => {
            rfd::MessageDialog::new()
                .set_title("Codex Switcher")
                .set_description("Не удалось прочитать settings.toml. Файл сохранён без изменений.")
                .show();
            return Ok(());
        }
    };
    let opt = eframe::NativeOptions {
        persist_window: false,
        viewport: ViewportBuilder::default()
            .with_inner_size([398., 542.])
            .with_resizable(false)
            .with_decorations(false)
            .with_taskbar(false)
            .with_active(false)
            .with_icon(IconData {
                rgba: icon_pixels(),
                width: 32,
                height: 32,
            })
            .with_always_on_top(),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        opt,
        Box::new(move |cc| Ok(Box::new(App::new(cc, settings)))),
    )
}
fn font(size: f32) -> FontId {
    if size >= 16. {
        FontId::new(size, FontFamily::Name("bold".into()))
    } else {
        FontId::proportional(size)
    }
}
fn text(ui: &Ui, p: Pos2, w: f32, s: &str, size: f32, c: Color32) {
    let mut job = e::text::LayoutJob::simple_singleline(s.to_owned(), font(size), c);
    job.wrap.max_width = w.max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let g = ui.fonts(|f| f.layout_job(job));
    ui.painter().galley(p - vec2(0., g.size().y / 2.), g, c);
}
fn box_at(p: Pos2, w: f32, h: f32) -> Rect {
    Rect::from_min_size(p, vec2(w, h))
}
fn btn(ui: &mut Ui, r: Rect, s: &str, bg: Color32, fg: Color32) -> Response {
    let resp = ui
        .allocate_rect(r, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    ui.painter().rect_filled(
        r,
        7.,
        if resp.hovered() {
            bg.gamma_multiply(1.22)
        } else {
            bg
        },
    );
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(14.),
        fg,
    );
    resp
}
fn remaining(q: Option<&QuotaSnapshot>) -> Option<f32> {
    let q = q?;
    let lim = q.limit?;
    if lim <= 0. {
        return None;
    }
    Some((100. - q.used? * 100. / lim).clamp(0., 100.) as f32)
}
fn date(s: &str, fmt: &str) -> String {
    if let Ok(t) = s.parse::<DateTime<Local>>() {
        return t.format(fmt).to_string();
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d.format("%d.%m.%Y").to_string();
    }
    s.to_string()
}
fn reset_label(period: &str, reset: &str, now: i64) -> Option<String> {
    let seconds = DateTime::parse_from_rfc3339(reset).ok()?.timestamp() - now;
    let left = match seconds {
        ..=0 => return Some(format!("Сброс {period} прошёл")),
        1..=59 => "< 1 мин".into(),
        86400.. => {
            let hours = (seconds + 3599) / 3600;
            match (hours / 24, hours % 24) {
                (d, 0) => format!("{d} д"),
                (d, h) => format!("{d} д {h} ч"),
            }
        }
        _ => {
            let minutes = (seconds + 59) / 60;
            match (minutes / 60, minutes % 60) {
                (0, m) => format!("{m} мин"),
                (h, 0) => format!("{h} ч"),
                (h, m) => format!("{h} ч {m} мин"),
            }
        }
    };
    Some(format!("Сброс {period} через {left}"))
}

fn weekly_reset(s: &SubscriptionSnapshot, now: i64) -> Option<String> {
    if remaining(s.weekly.as_ref())? > 0.01 {
        return None;
    }
    reset_label("7 д", s.weekly.as_ref()?.reset_at.as_deref()?, now)
}

#[test]
fn weekly_only_when_week_is_exhausted() {
    let mut s = SubscriptionSnapshot {
        weekly: Some(QuotaSnapshot {
            used: Some(20.),
            limit: Some(100.),
            reset_at: Some("1970-01-03T04:00:00Z".into()),
        }),
        ..Default::default()
    };
    for used in [None, Some(20.), Some(99.9)] {
        s.five_hour = Some(QuotaSnapshot {
            used,
            limit: Some(100.),
            reset_at: None,
        });
        assert_eq!(weekly_reset(&s, 0), None);
    }
    s.weekly.as_mut().unwrap().used = Some(100.);
    assert_eq!(
        weekly_reset(&s, 0).as_deref(),
        Some("Сброс 7 д через 2 д 4 ч")
    );
    assert_eq!(
        weekly_reset(&s, 52 * 3600).as_deref(),
        Some("Сброс 7 д прошёл")
    );
    s.weekly = None;
    assert_eq!(weekly_reset(&s, 0), None);
}

#[test]
fn countdown_boundaries() {
    let reset = "2026-12-24T03:06:00+03:00";
    let at = DateTime::parse_from_rfc3339(reset).unwrap().timestamp();
    for (seconds, label) in [
        (18_000, "Сброс 5 ч через 5 ч"),
        (7_801, "Сброс 5 ч через 2 ч 11 мин"),
        (60, "Сброс 5 ч через 1 мин"),
        (59, "Сброс 5 ч через < 1 мин"),
        (0, "Сброс 5 ч прошёл"),
        (-1, "Сброс 5 ч прошёл"),
    ] {
        assert_eq!(
            reset_label("5 ч", reset, at - seconds).as_deref(),
            Some(label)
        );
    }
    assert_eq!(reset_label("5 ч", "", at), None);
}

fn meter(ui: &Ui, p: Pos2, w: f32, label: &str, q: Option<&QuotaSnapshot>, color: Color32) {
    let v = remaining(q);
    let c = if v.is_some_and(|x| x < 12.) {
        WARN
    } else {
        color
    };
    text(ui, p, w, label, 14., DIM);
    text(
        ui,
        p + vec2(0., 32.),
        w,
        &v.map_or("—".into(), |x| format!("{x:.0}%")),
        32.,
        TXT,
    );
    let r = box_at(p + vec2(0., 58.), w, 6.);
    ui.painter().rect_filled(r, 3., LINE);
    if let Some(x) = v.filter(|x| *x > 0.) {
        ui.painter()
            .rect_filled(box_at(r.min, (w * x / 100.).max(3.), 6.), 3., c);
    }
    let reset = q
        .and_then(|q| q.reset_at.as_deref())
        .and_then(|s| {
            let week = label == "На неделю" && v.is_some_and(|x| x <= 0.01);
            let five = label == "Остаток на 5 ч";
            (week || five)
                .then(|| {
                    reset_label(
                        if week { "7 д" } else { "5 ч" },
                        s,
                        Local::now().timestamp(),
                    )
                })
                .flatten()
        })
        .unwrap_or_else(|| {
            q.and_then(|q| q.reset_at.as_deref())
                .map(|s| format!("Сброс {}", date(s, "%d.%m в %H:%M")))
                .unwrap_or_else(|| "Нет замера".into())
        });
    text(ui, p + vec2(0., 82.), w, &reset, 12.5, DIM);
}
fn avatar(ui: &Ui, p: Pos2, a: &Account, active: bool) {
    let c = if active {
        MINT
    } else if a.id == "cli" {
        BLUE
    } else {
        Color32::from_rgb(211, 182, 255)
    };
    ui.painter()
        .circle_filled(p, 17., c.gamma_multiply(0.26).to_opaque());
    ui.painter().text(
        p,
        Align2::CENTER_CENTER,
        a.name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
        font(16.),
        c,
    );
}
struct Login {
    cancel: mpsc::Sender<()>,
    progress: mpsc::Receiver<String>,
    result: mpsc::Receiver<anyhow::Result<String>>,
}
struct App {
    login: Option<Login>,
    s: AppSettings,
    panel: Panel,
    active: Option<String>,
    meta: Vec<Info>,
    last: Instant,
    focused: bool,
    page: u8,
    edit: String,
    name: String,
    paths: [String; 3],
    msg: String,
    error: bool,
    job: Option<mpsc::Receiver<anyhow::Result<SwitchResult>>>,
}
impl App {
    fn new(cc: &eframe::CreationContext, s: AppSettings) -> Self {
        let ctx = &cc.egui_ctx;
        let mut f = FontDefinitions::default();
        for (name, file, family) in [
            ("ui", "segoeui.ttf", FontFamily::Proportional),
            ("semibold", "seguisb.ttf", FontFamily::Name("bold".into())),
        ] {
            let fam = f.families[&FontFamily::Proportional].clone();
            f.families.insert(family.clone(), fam);
            if let Ok(bytes) = std::fs::read(format!("C:/Windows/Fonts/{file}")) {
                f.font_data.insert(name.into(), FontData::from_owned(bytes));
                f.families.get_mut(&family).unwrap().insert(0, name.into());
            }
        }
        ctx.set_fonts(f);
        ctx.set_visuals(Visuals::dark());
        ctx.style_mut(|s| {
            s.spacing.item_spacing = vec2(0., 0.);
            s.spacing.button_padding = vec2(10., 7.);
            s.text_styles
                .insert(TextStyle::Body, FontId::proportional(14.));
        });
        let mut a = Self {
            s,
            panel: Panel::new(cc),
            active: None,
            meta: vec![],
            last: Instant::now(),
            focused: false,
            page: 0,
            edit: String::new(),
            name: String::new(),
            paths: Default::default(),
            msg: String::new(),
            error: false,
            job: None,
            login: None,
        };
        if a.s.pending() {
            a.start_login(false, ctx.clone())
        } else {
            a.refresh();
        }
        a
    }
    fn start_login(&mut self, begin: bool, ctx: Context) {
        let (cancel, rx) = mpsc::channel();
        let (tx, progress) = mpsc::channel();
        let (done, result) = mpsc::channel();
        self.login = Some(Login {
            cancel,
            progress,
            result,
        });
        self.page = 6;
        self.error = false;
        self.msg = if begin {
            "Подготавливаю профиль…"
        } else {
            "Ожидаю входа в Codex"
        }
        .into();
        let mut s = self.s.clone();
        std::thread::spawn(move || {
            let _ = done.send(s.login_worker(begin, rx, tx));
            ctx.request_repaint()
        });
    }
    fn poll_login(&mut self) {
        let Some(l) = &self.login else { return };
        for m in l.progress.try_iter() {
            self.msg = m;
        }
        let result = match l.result.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!("Вход прерван")),
        };
        self.login = None;
        match AppSettings::load() {
            Ok(s) => self.s = s,
            Err(e) => {
                self.fail(e);
                return;
            }
        }
        match result {
            Ok(m) => self.ok(&m),
            Err(e) => {
                self.fail(e);
                self.page = if self.s.pending() { 6 } else { 0 }
            }
        }
        if !self.s.pending() {
            self.refresh()
        }
    }
    fn refresh(&mut self) {
        if self.login.is_some() || self.s.pending() {
            return;
        }
        self.last = Instant::now();
        if profile::refresh(&mut self.s) {
            self.persist()
        }
        self.active = self.s.current_account_id();
        self.meta = self
            .s
            .accounts
            .iter()
            .map(|a| profile::info(&a.config_path, &a.auth_path))
            .collect();
    }
    fn persist(&mut self) {
        if let Err(err) = self.s.save() {
            self.fail(err)
        }
    }
    fn fail(&mut self, err: impl ToString) {
        self.error = true;
        self.msg = err.to_string()
    }
    fn ok(&mut self, s: &str) {
        self.error = false;
        self.msg = s.into();
        self.page = 0
    }
    fn edit(&mut self, a: &Account) {
        self.page = 2;
        self.edit = a.id.clone();
        self.name = a.name.clone();
        self.msg.clear()
    }
    fn switch(&mut self, a: Account, ctx: Context) {
        let s = self.s.clone();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.ok("Переключаем профиль…");
        std::thread::spawn(move || {
            let _ = tx.send(s.switch_account(&a));
            ctx.request_repaint()
        });
    }
    fn home(&mut self, ui: &mut Ui) {
        let w = ui.available_width();
        let p = ui.cursor().min;
        let active = self
            .s
            .accounts
            .iter()
            .position(|a| Some(&a.id) == self.active.as_ref());
        let h = if active.is_some_and(|i| !self.meta[i].api) {
            206.
        } else {
            102.
        };
        let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        ui.painter().rect(r, 14., TILE, Stroke::new(1_f32, LINE));
        if let Some(i) = active {
            let a = self.s.accounts[i].clone();
            let m = &self.meta[i];
            let snap = a.subscription.as_ref();
            avatar(ui, p + vec2(34., 33.), &a, true);
            text(ui, p + vec2(61., 23.), w - 111., &a.name, 18., TXT);
            let expiry = m
                .until
                .as_ref()
                .or_else(|| snap.and_then(|s| s.expires_at.as_ref()))
                .map(|v| format!("  ·  до {}", date(v, "%d.%m.%Y")))
                .unwrap_or_default();
            text(
                ui,
                p + vec2(61., 44.),
                w - 104.,
                &format!("Активен  ·  {}{}", m.plan, expiry),
                13.,
                MINT,
            );
            if !m.api {
                let mw = (w - 54.) / 2.;
                meter(
                    ui,
                    p + vec2(17., 82.),
                    mw,
                    "Остаток на 5 ч",
                    snap.and_then(|s| s.five_hour.as_ref()),
                    MINT,
                );
                meter(
                    ui,
                    p + vec2(37. + mw, 82.),
                    mw,
                    "На неделю",
                    snap.and_then(|s| s.weekly.as_ref()),
                    BLUE,
                );
                let stamp = snap
                    .and_then(|s| s.fetched_at.as_ref())
                    .map(|v| format!("Замер Codex  ·  {}", date(v, "%d.%m в %H:%M")))
                    .unwrap_or_else(|| "Ждём данные об использовании от Codex".into());
                text(ui, p + vec2(17., 189.), w - 34., &stamp, 12.5, DIM);
            } else {
                text(
                    ui,
                    p + vec2(17., 79.),
                    w - 34.,
                    "Для API-ключа лимиты ChatGPT недоступны",
                    13.,
                    DIM,
                )
            }
            if btn(
                ui,
                box_at(p + vec2(w - 44., 15.), 32., 32.),
                "•••",
                TILE,
                DIM,
            )
            .on_hover_text("Управление профилем")
            .clicked()
            {
                self.edit(&a)
            }
        } else {
            text(
                ui,
                p + vec2(16., 26.),
                w - 32.,
                "Новый профиль Codex",
                18.,
                TXT,
            );
            if btn(
                ui,
                box_at(p + vec2(16., 51.), w - 32., 36.),
                "Сохранить текущий аккаунт",
                MINT,
                BG,
            )
            .clicked()
            {
                self.save_current()
            }
        }
        ui.advance_cursor_after_rect(r);
        ui.add_space(16.);
        let (title, _) = ui.allocate_exact_size(vec2(w, 26.), Sense::hover());
        text(ui, title.min + vec2(1., 9.), w, "Другие аккаунты", 16., TXT);
        let rows = self.s.accounts.clone();
        for (i, a) in rows.into_iter().enumerate() {
            if Some(i) == active {
                continue;
            }
            let m = &self.meta[i];
            let now = Local::now().timestamp();
            let snapshot = a.subscription.as_ref().filter(|_| !m.api);
            let countdown = snapshot
                .and_then(|s| s.five_hour.as_ref()?.reset_at.as_deref())
                .and_then(|t| reset_label("5 ч", t, now));
            let weekly = snapshot.and_then(|s| weekly_reset(s, now));
            let timers = [(countdown, MINT), (weekly, BLUE)];
            let count = timers.iter().filter(|(label, _)| label.is_some()).count();
            let h = match count {
                0 => 66.,
                1 => 82.,
                _ => 102.,
            };
            let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
            let p = r.min;
            ui.painter().rect_filled(r, 11., TILE);
            avatar(ui, p + vec2(29., h / 2.), &a, false);
            let desc = if m.api {
                "API  ·  свой провайдер".into()
            } else if let Some(s) = &a.subscription {
                let fmt = |q| remaining(q).map_or("—".into(), |v| format!("{v:.0}%"));
                format!(
                    "{}  ·  5 ч {}   7 д {}",
                    m.plan,
                    fmt(s.five_hour.as_ref()),
                    fmt(s.weekly.as_ref())
                )
            } else {
                format!("{}  ·  нет замера", m.plan)
            };
            let y = if count > 0 { 19. } else { 22. };
            text(ui, p + vec2(55., y), w - 198., &a.name, 16., TXT);
            text(ui, p + vec2(55., y + 22.), w - 194., &desc, 12.5, DIM);
            for (line, (label, color)) in timers
                .into_iter()
                .filter_map(|(label, color)| Some((label?, color)))
                .enumerate()
            {
                text(
                    ui,
                    p + vec2(55., 62. + line as f32 * 20.),
                    w - 194.,
                    &label,
                    12.,
                    color,
                );
            }
            if btn(
                ui,
                box_at(p + vec2(w - 139., h / 2. - 17.), 99., 34.),
                "Переключить",
                LINE,
                TXT,
            )
            .on_hover_text(if self.s.restart.enabled {
                "Перезапустит Codex Desktop. Завершите текущие задачи."
            } else {
                "Заменить файлы без перезапуска"
            })
            .clicked()
            {
                self.switch(a.clone(), ui.ctx().clone())
            }
            if btn(
                ui,
                box_at(p + vec2(w - 38., h / 2. - 17.), 31., 34.),
                "•••",
                TILE,
                DIM,
            )
            .on_hover_text(&a.name)
            .clicked()
            {
                self.edit(&a)
            }
            ui.advance_cursor_after_rect(r);
            ui.add_space(7.);
        }
    }
    fn save_current(&mut self) {
        let n = self.s.accounts.len();
        match self.s.save_current_account() {
            Ok(_) => {
                self.ok(if self.s.accounts.len() == n {
                    "Этот аккаунт уже в списке"
                } else {
                    "Аккаунт сохранён"
                });
                self.persist();
                self.refresh()
            }
            Err(e) => self.fail(e),
        }
    }
    fn forms(&mut self, ui: &mut Ui) {
        let w = ui.available_width();
        let button = |ui: &mut Ui, s: &str, c: Color32| {
            ui.add_space(10.);
            let r = box_at(ui.cursor().min, w, 36.);
            btn(ui, r, s, if c == BG { MINT } else { TILE }, c).clicked()
        };
        if self.page == 5 {
            ui.add_space(10.);
            ui.label(RichText::new("Войти с нуля").size(20.).color(TXT));
            ui.add_space(9.);
            ui.label(RichText::new("Виджет сохранит текущие файлы и подготовит чистый профиль. После входа в Codex аккаунт появится в списке автоматически.").color(DIM));
            ui.add_space(12.);
            ui.label(RichText::new(if self.s.restart.enabled{"Codex перезапустится. Сначала завершите активные задачи."}else{"Автоперезапуск выключен. Закройте Codex до создания профиля и откройте его после."}).color(WARN));
            if button(ui, "Создать и переключиться", BG) {
                self.start_login(true, ui.ctx().clone())
            }
            ui.add_space(22.);
            ui.separator();
            ui.add_space(16.);
            ui.label(RichText::new("Уже есть файлы?").size(17.).color(TXT));
            if button(ui, "Импортировать config.toml и auth.json", TXT) {
                self.page = 1
            }
            if button(ui, "Сохранить текущий аккаунт", TXT) {
                self.save_current()
            }
            return;
        }
        if self.page == 6 {
            ui.add_space(18.);
            ui.label(RichText::new("Новый профиль").size(21.).color(TXT));
            ui.add_space(12.);
            ui.label(RichText::new("Войдите в Codex. Виджет можно свернуть, он продолжит следить за файлами входа.").color(DIM));
            ui.add_space(15.);
            if !self.s.restart.enabled {
                ui.label("Откройте Codex вручную. Перед отменой закройте его.");
                ui.add_space(10.);
            }
            ui.label(RichText::new(&self.msg).color(if self.error { WARN } else { MINT }));
            ui.add_space(12.);
            if let Some(l) = &self.login {
                if button(ui, "Отменить и вернуть прежний профиль", TXT)
                {
                    let _ = l.cancel.send(());
                    self.msg = "Отменяю вход…".into()
                }
            } else if button(ui, "Продолжить ожидание", TXT) {
                self.start_login(false, ui.ctx().clone())
            }
            if button(ui, "Свернуть", TXT) {
                self.panel.hide(ui.ctx())
            }
            return;
        }
        if self.page == 3 {
            ui.label("Codex Desktop");
            ui.add_space(10.);
            if ui
                .checkbox(
                    &mut self.s.restart.enabled,
                    " Перезапускать при смене аккаунта",
                )
                .changed()
            {
                self.persist()
            }
            ui.add_space(12.);
            ui.label(RichText::new("При переключении приложение закроется, в том числе в фоне. Сначала завершите задачи.").color(DIM));
            if button(ui, "Сохранить текущий аккаунт", TXT) {
                self.save_current()
            }
            if button(ui, "Импортировать из файлов", TXT) {
                self.name.clear();
                self.paths = Default::default();
                self.page = 1
            }
            if button(ui, "Обновить данные лимитов", TXT) {
                self.refresh();
                self.page = 0
            }
            if button(ui, "Выйти из виджета", WARN) {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close)
            }
            return;
        }
        if self.page == 4 {
            ui.label(format!("Удалить профиль «{}»?", self.name));
            ui.add_space(10.);
            ui.label("Будут удалены только копии профиля в виджете. Файлы Codex, резервные копии и оригиналы останутся.");
            if button(ui, "Удалить профиль", WARN) {
                let result = self.s.remove_account(&self.edit);
                self.refresh();
                match result {
                    Ok(_) => self.ok("Профиль удалён"),
                    Err(e) => self.fail(e),
                }
            }
            if button(ui, "Отмена", TXT) {
                self.page = 2
            }
            return;
        }
        ui.label("Название");
        ui.add_space(6.);
        ui.add_sized(
            [w, 32.],
            TextEdit::singleline(&mut self.name).hint_text("Определить автоматически"),
        );
        if self.page == 1 {
            for (i, label) in [
                "config.toml",
                "auth.json",
                "subscription.json  ·  необязательно",
            ]
            .iter()
            .enumerate()
            {
                ui.add_space(12.);
                ui.label(*label);
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [w - 83., 32.],
                        TextEdit::singleline(&mut self.paths[i]).hint_text("Путь к файлу"),
                    );
                    ui.add_space(6.);
                    if ui.add_sized([75., 32.], Button::new("Выбрать")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_file() {
                            self.paths[i] = p.display().to_string()
                        }
                    }
                });
            }
            if button(ui, "Добавить аккаунт", BG) {
                let [c, a, s] = self
                    .paths
                    .clone()
                    .map(|v| PathBuf::from(v.trim().trim_matches('"')));
                let n = self.s.accounts.len();
                match self.s.import_account(
                    &self.name,
                    &c,
                    &a,
                    (!s.as_os_str().is_empty()).then_some(s.as_path()),
                ) {
                    Ok(_) => {
                        self.ok(if n == self.s.accounts.len() {
                            "Этот аккаунт уже добавлен"
                        } else {
                            "Аккаунт добавлен"
                        });
                        self.persist();
                        self.refresh()
                    }
                    Err(e) => self.fail(e),
                }
            }
        } else {
            if let Some(i) = self.s.accounts.iter().position(|a| a.id == self.edit) {
                let m = &self.meta[i];
                let snap = self.s.accounts[i].subscription.as_ref();
                if !m.api {
                    ui.add_space(10.);
                    let (r, _) = ui.allocate_exact_size(vec2(w, 108.), Sense::hover());
                    meter(
                        ui,
                        r.min + vec2(0., 10.),
                        w / 2. - 10.,
                        "Остаток на 5 ч",
                        snap.and_then(|s| s.five_hour.as_ref()),
                        MINT,
                    );
                    meter(
                        ui,
                        r.min + vec2(w / 2. + 6., 10.),
                        w / 2. - 10.,
                        "На неделю",
                        snap.and_then(|s| s.weekly.as_ref()),
                        BLUE,
                    );
                    if let Some(v) = &m.until {
                        ui.label(format!("{} до {}", m.plan, date(v, "%d.%m.%Y")));
                    }
                    if let Some(v) = snap.and_then(|s| s.fetched_at.as_ref()) {
                        ui.label(format!("Замер {}", date(v, "%d.%m.%Y в %H:%M")));
                    }
                }
            }
            if button(ui, "Сохранить название", BG) {
                match self.s.rename_account(&self.edit, &self.name) {
                    Ok(()) => {
                        self.ok("Название сохранено");
                        self.persist()
                    }
                    Err(e) => self.fail(e),
                }
            }
            if self.active.as_ref() == Some(&self.edit)
                && button(ui, "Обновить текущую сессию", TXT)
            {
                self.session()
            }
            if button(ui, "Удалить из виджета…", WARN) {
                self.page = 4
            }
        }
    }
    fn session(&mut self) {
        if let Some(id) = self.s.current_account_id() {
            match self.s.update_account_from_current(&id) {
                Ok(()) => {
                    self.ok("Сессия сохранена");
                    self.refresh()
                }
                Err(e) => self.fail(e),
            }
        } else {
            self.fail("Сначала сохраните текущий аккаунт")
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.panel.align(ctx);
        self.poll_login();
        if (self.job.is_some() || self.login.is_some())
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if let Some(rx) = &self.job {
            if let Ok(res) = rx.try_recv() {
                self.job = None;
                match res {
                    Ok(r) => {
                        debug_assert!(r.backup_dir.is_dir() && r.backed_up.len() <= 2);
                        if let Some(e) = r.restart_warning {
                            self.fail(format!("Файлы заменены. Проверьте запуск. {e}"))
                        } else if r.restarted {
                            self.ok("Codex перезапущен")
                        } else {
                            self.ok("Файлы заменены")
                        }
                    }
                    Err(e) => self.fail(e),
                }
                self.refresh()
            }
        }
        let focused = self.panel.visible();
        let value = self
            .s
            .accounts
            .iter()
            .position(|a| self.active.as_ref() == Some(&a.id))
            .map_or(-1, |i| {
                if self.meta.get(i).is_some_and(|m| m.api) {
                    -2
                } else {
                    remaining(
                        self.s.accounts[i]
                            .subscription
                            .as_ref()
                            .and_then(|s| s.five_hour.as_ref()),
                    )
                    .map_or(-1, |v| v.round() as i32)
                }
            });
        self.panel
            .value(if self.login.is_some() { -1 } else { value });
        if focused && !self.focused && self.last.elapsed().as_secs() > 2 && self.job.is_none() {
            self.refresh()
        }
        self.focused = focused;
        if self.page == 6 && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.panel.hide(ctx)
        } else if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.page == 0 || self.page == 6 {
                self.panel.hide(ctx)
            } else {
                self.page = 0
            }
        }
        if self.last.elapsed().as_secs() > 40 && self.job.is_none() {
            self.refresh()
        }
        if !focused {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(if self.job.is_some() {
            150
        } else {
            1500
        }));
        CentralPanel::default()
            .frame(Frame::none().fill(BG).inner_margin(16.))
            .show(ctx, |ui| {
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(vec2(w, 44.), Sense::hover());
                let p = r.min;
                let title = [
                    "Codex",
                    "Новый аккаунт",
                    "Профиль",
                    "Настройки",
                    "Удаление",
                    "Добавить аккаунт",
                    "Вход в Codex",
                ][self.page as usize];
                if self.page == 0 {
                    let o = p + vec2(0., 2.);
                    ui.painter().rect_filled(box_at(o, 31., 31.), 9., MINT);
                    for (a, b) in [
                        ((7., 9.), (14., 15.)),
                        ((14., 15.), (7., 21.)),
                        ((15., 21.), (24., 21.)),
                    ] {
                        ui.painter().line_segment(
                            [o + vec2(a.0, a.1), o + vec2(b.0, b.1)],
                            Stroke::new(2.3_f32, BG),
                        );
                    }
                } else if self.page != 6 && btn(ui, box_at(p, 32., 34.), "‹", TILE, TXT).clicked()
                {
                    self.page = 0;
                    self.msg.clear()
                }
                text(ui, p + vec2(42., 16.), w - 146., title, 21., TXT);
                if self.page == 0
                    && self.job.is_none()
                    && btn(
                        ui,
                        box_at(p + vec2(w - 112., 0.), 74., 34.),
                        "Меню",
                        TILE,
                        TXT,
                    )
                    .clicked()
                {
                    self.page = 3;
                    self.msg.clear()
                }
                if btn(ui, box_at(p + vec2(w - 32., 0.), 32., 34.), "×", BG, DIM)
                    .on_hover_text("Скрыть панель")
                    .clicked()
                {
                    self.panel.hide(ctx)
                }
                ui.advance_cursor_after_rect(r);
                let footer = if self.page == 0 { 68. } else { 29. };
                let height = (ui.available_height() - footer).max(90.);
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    ScrollArea::vertical()
                        .id_salt(self.page)
                        .max_height(height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(w - 1.);
                            if self.page == 0 {
                                self.home(ui)
                            } else {
                                self.forms(ui)
                            }
                        });
                });
                let b = pos2(p.x, ui.max_rect().bottom() - footer + 4.);
                if self.page == 0 && self.job.is_none() {
                    if btn(ui, box_at(b, w * 0.5 - 4., 35.), "+  Добавить", TILE, TXT).clicked()
                    {
                        self.page = 5;
                        self.name.clear();
                        self.paths = Default::default();
                        self.msg.clear()
                    }
                    if btn(
                        ui,
                        box_at(b + vec2(w * 0.5 + 4., 0.), w * 0.5 - 4., 35.),
                        "Обновить сессию",
                        TILE,
                        MINT,
                    )
                    .on_hover_text("Сохранить текущие файлы после повторного входа")
                    .clicked()
                    {
                        self.session()
                    }
                }
                if self.page == 6 {
                    return;
                }
                let status = if !self.msg.is_empty() {
                    self.msg.as_str()
                } else if self.page == 0 {
                    "Сохранить текущий аккаунт"
                } else {
                    ""
                };
                let sr = box_at(pos2(p.x, ui.max_rect().bottom() - 22.), w, 25.);
                if self.msg.is_empty() && self.page == 0 {
                    if btn(ui, sr, status, BG, DIM).clicked() {
                        self.save_current()
                    }
                } else {
                    text(
                        ui,
                        sr.left_center(),
                        w,
                        status,
                        13.,
                        if self.error { WARN } else { MINT },
                    );
                    if ui
                        .interact(sr, ui.id().with("msg"), Sense::click())
                        .on_hover_text(status)
                        .clicked()
                    {
                        self.msg.clear()
                    }
                }
            });
    }
}
