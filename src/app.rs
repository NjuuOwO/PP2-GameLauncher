//! The launcher window (egui). Replaces the WPF views (`MainWindow`, `Views/*`).
//! The UI thread never blocks on the network: workers update shared state and request repaints.

use crate::backup::BackupKind;
use crate::constants::{backups_dir, DOCUMENTS_FOLDER, LAUNCHER_VERSION, LOGO_PNG, SAVE_FOLDER};
use crate::lang::{fmt, t, tip};
use crate::mods::{self, ModEntry, BROWSER, INSTALL};
use crate::profile::{self, GameProfile, BUILD_PACKED, GT_TDU1, GT_TDU2, GT_TDU2DEV};
use crate::registry::{self, AudioMode};
use crate::state::{self, lock, Fetch, NavRequest};
use crate::update::{self, UI as UPDATE_UI};
use crate::theme::p as pal;
use crate::winutil::{self, Icon};
use eframe::egui::{self, Color32, FontId, Margin, RichText, Rounding, Sense, Stroke, TextureHandle, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Home,
    Settings,
    Profiles,
    ProfileEdit,
    Service,
    Info,
    About,
    GameUpdate,
    LauncherUpdate,
    ModBrowser,
    ModDetail(usize),
    InstalledMods,
}

#[derive(Default)]
struct ProfileEdit {
    original_name: Option<String>,
    name: String,
    path: String,
    args: String,
    laa: bool,
    cores: bool,
    prio: bool,
    dirt: bool,
    damage: bool,
    online: bool,
    steam: bool,
    build: u8,
    usermods: Vec<profile::Gamemod>,
    version: Option<winutil::VersionInfo>,
    size: Arc<Mutex<Option<u64>>>,
}

impl ProfileEdit {
    fn new() -> Self {
        Self { dirt: true, damage: true, online: true, ..Default::default() }
    }

    fn from_profile(p: &GameProfile) -> Self {
        let mut e = Self {
            original_name: Some(p.Profilename.clone()),
            name: p.Profilename.clone(),
            path: p.Gamepath.clone(),
            args: p.Arguments.clone(),
            laa: p.LAAEnabled,
            cores: p.UseMoreCores,
            prio: p.HighPrio,
            dirt: p.VehicleDirt,
            damage: p.VehicleDamage,
            online: p.OnlineMode,
            steam: p.SteamBuild,
            build: p.Build,
            usermods: p.Usermods.clone(),
            ..Default::default()
        };
        e.inspect();
        e
    }

    fn gametype(&self) -> u8 {
        profile::detect_gametype(&self.path)
    }

    fn base_dir(&self) -> String {
        profile::base_dir_of(&self.path)
    }

    /// Reads the version resource and computes the install size in the background.
    fn inspect(&mut self) {
        self.version = winutil::file_version(&self.path);
        let size = Arc::new(Mutex::new(None));
        self.size = size.clone();
        let dir = PathBuf::from(self.base_dir());
        if dir.is_dir() {
            std::thread::spawn(move || {
                *lock(&size) = Some(profile::dir_size(&dir));
                state::repaint();
            });
        }
    }
}

static ABOUT_STARTED: LazyLock<Mutex<bool>> = LazyLock::new(|| Mutex::new(false));

pub struct App {
    view: View,
    logo: TextureHandle,
    avatar: Option<(u64, TextureHandle)>,
    /// Mod pictures by (load generation, slot); the entry address detects a replaced mod.
    mod_tex: HashMap<(u64, usize), (usize, TextureHandle)>,
    news_index: usize,
    edit: ProfileEdit,
    cloud_user: String,
    cloud_pass: String,
    service_opened: bool,
    max_saves: String,
    installed_page: usize,
    about_clicks: u32,
    excl_input: String,
    auto_sync: Option<bool>,
    _tray: Option<tray_icon::TrayIcon>,
    backups: Option<(std::time::Instant, Vec<crate::backup::BackupEntry>)>,
    confirm_delete: Option<(PathBuf, std::time::Instant)>,
    /// Out-of-sync cloud dialog being shown.
    sync_prompt: Option<crate::cloud::SyncPrompt>,
    /// Cloud reachability check started by "Play" (result: reachable).
    play_check: Option<Arc<Mutex<Option<bool>>>>,
    /// "Cloud not reachable" dialog before the game starts; with its "don't show again" box.
    offline_dialog: Option<bool>,
    /// White social-media icons (GitHub, Facebook, YouTube, X), loaded on first use.
    social: Option<Vec<TextureHandle>>,
    /// A manual backup is being written.
    creating_backup: Arc<std::sync::atomic::AtomicBool>,
    audio: Option<AudioMode>,
    /// Font set currently loaded (None until the first call): Some(true) = with the CJK font.
    cjk_loaded: Option<bool>,
    prefs: crate::theme::UiPrefs,
    /// Preferences changed by a drag (colour picker): saved once the mouse is released.
    prefs_dirty: bool,
    theme_poll: std::time::Instant,
    /// Information page: full public address shown (hidden again after every start).
    show_ip: bool,
    /// First start with the launcher inside a game folder: `TestDrive2.exe` next to it,
    /// offered as a new profile (path, profile name being typed).
    first_run: Option<(String, String)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        state::set_ctx(ctx.clone());
        let prefs = crate::theme::load();
        crate::theme::apply(prefs.theme);
        crate::theme::set_accent(prefs.accent);
        style(ctx);
        ctx.set_zoom_factor(prefs.text_scale);
        let logo_img = state::decode_image(LOGO_PNG, 256).unwrap_or_else(|| egui::ColorImage::new([1, 1], Color32::TRANSPARENT));
        let logo = ctx.load_texture("logo", logo_img, egui::TextureOptions::LINEAR);
        let (user, pass) = crate::db::get(|d| {
            (d.Usersettings.Acountname.clone().unwrap_or_default(), d.Usersettings.Accountpassword.clone().unwrap_or_default())
        });
        let mut app = Self {
            view: View::Home,
            logo,
            avatar: None,
            mod_tex: HashMap::new(),
            news_index: 0,
            edit: ProfileEdit::new(),
            cloud_user: user,
            cloud_pass: pass,
            service_opened: false,
            max_saves: crate::db::get(|d| d.Usersettings.NumOfBackups.to_string()),
            installed_page: 0,
            about_clicks: 0,
            excl_input: String::new(),
            auto_sync: None,
            _tray: crate::tray::create(),
            backups: None,
            confirm_delete: None,
            creating_backup: Default::default(),
            social: None,
            sync_prompt: None,
            play_check: None,
            offline_dialog: None,
            audio: None,
            cjk_loaded: None,
            prefs,
            prefs_dirty: false,
            theme_poll: std::time::Instant::now(),
            show_ip: false,
            first_run: first_run_game().map(|p| (p, "TDU2".to_string())),
        };
        app.sync_fonts(ctx);
        // Debug builds only: open a page directly (used for UI screenshots).
        if cfg!(debug_assertions) {
            let v = match std::env::var("PP2_VIEW").unwrap_or_default().as_str() {
                "settings" => Some(View::Settings),
                "profiles" => Some(View::Profiles),
                "service" => Some(View::Service),
                "info" => Some(View::Info),
                "about" => Some(View::About),
                "mods" => Some(View::ModBrowser),
                "update" => Some(View::GameUpdate),
                "launcher_update" => {
                    // Sample release with every Markdown element the notes renderer supports.
                    let body = "Short intro with **bold**, *italic* and `code`.\n\n## What's new\n- Exe icon and version info\n- Install guide with a **language picker**\n  - new screenshots\n  - updated text\n1. Download `Uplauncher.exe`\n2. Replace the old file\n\n> Settings are kept.\n\n```\nUplauncher.exe -Skipupnp\n```\n---\n**Full Changelog**: https://github.com/NjuuOwO/PP2-GameLauncher/compare/v1.0...v1.0.1";
                    lock(&crate::selfupdate::STATE).check = crate::selfupdate::Check::Available(crate::selfupdate::Release {
                        tag_name: "v9.9.9".into(),
                        name: Some("9.9.9".into()),
                        body: Some(body.into()),
                        html_url: "https://github.com/NjuuOwO/PP2-GameLauncher/releases".into(),
                        assets: Vec::new(),
                    });
                    Some(View::LauncherUpdate)
                }
                "installed" => Some(View::InstalledMods),
                "mods_queue" => {
                    std::thread::spawn(|| {
                        for _ in 0..100 {
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            let n: usize = std::env::var("PP2_QUEUE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
                            let e: Vec<_> = lock(&BROWSER).entries.iter().flatten().take(n).cloned().collect();
                            if e.len() == n {
                                e.iter().for_each(mods::queue_toggle);
                                state::repaint();
                                return;
                            }
                        }
                    });
                    Some(View::ModBrowser)
                }
                "service_download" => {
                    std::thread::spawn(|| {
                        for _ in 0..100 {
                            if lock(&crate::cloud::CLOUD).logged_in && !lock(&crate::cloud::CLOUD).busy {
                                crate::cloud::download();
                                return;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(200));
                        }
                    });
                    Some(View::Service)
                }
                "update_check" => {
                    update::start(false);
                    Some(View::GameUpdate)
                }
                "edit" => {
                    if let Some(p) = state::current_profile() {
                        app.edit = ProfileEdit::from_profile(&p);
                    }
                    Some(View::ProfileEdit)
                }
                _ => None,
            };
            if let Some(v) = v {
                app.go(v);
            }
        }
        app
    }

    /// The CJK font is large – only load it when Chinese is selected.
    fn sync_fonts(&mut self, ctx: &egui::Context) {
        let want = crate::db::get(|d| d.Usersettings.LangId) == 15;
        if Some(want) == self.cjk_loaded {
            return;
        }
        let mut fonts = egui::FontDefinitions::default();
        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        // "bold" family for Markdown bold text (egui has no bold weight of its own); falls back
        // to the normal fonts, so the family always exists.
        let mut bold = Vec::new();
        for f in ["seguisb.ttf", "segoeuib.ttf"] {
            if let Ok(bytes) = std::fs::read(Path::new(&windir).join("Fonts").join(f)) {
                fonts.font_data.insert("bold".into(), egui::FontData::from_owned(bytes));
                bold.push("bold".to_string());
                break;
            }
        }
        bold.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
        if want {
            for f in ["msyh.ttc", "simsun.ttc", "msjh.ttc"] {
                if let Ok(bytes) = std::fs::read(Path::new(&windir).join("Fonts").join(f)) {
                    fonts.font_data.insert("cjk".into(), egui::FontData::from_owned(bytes));
                    for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                        fonts.families.entry(fam).or_default().push("cjk".into());
                    }
                    break;
                }
            }
        }
        if want && fonts.font_data.contains_key("cjk") {
            bold.push("cjk".into());
        }
        fonts.families.insert(egui::FontFamily::Name(crate::markdown::BOLD.into()), bold);
        ctx.set_fonts(fonts);
        self.cjk_loaded = Some(want);
    }

    fn go(&mut self, v: View) {
        if v == View::Service && !self.service_opened {
            self.service_opened = true;
            crate::cloud::auto_login();
        }
        if v == View::Settings {
            self.audio = Some(registry::audio_mode());
        }
        if v == View::Info {
            crate::hwinfo::ensure_loaded();
        }
        if v == View::InstalledMods {
            mods::check_updates();
        }
        if v == View::About {
            let mut s = lock(&ABOUT_STARTED);
            if !*s {
                *s = true;
                crate::startup::load_about();
            }
        }
        if v == View::ModBrowser && lock(&BROWSER).generation == 0 {
            mods::load_all();
        }
        if v == View::Home {
            crate::startup::refresh_home();
        }
        self.view = v;
    }
}

fn style(ctx: &egui::Context) {
    let c = pal();
    let mut v = if crate::theme::is_light() { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = c.bg;
    v.window_fill = c.panel;
    v.extreme_bg_color = c.field;
    v.faint_bg_color = c.panel;
    v.override_text_color = Some(c.text);
    v.hyperlink_color = c.accent;
    v.selection.bg_fill = c.selection;
    v.selection.stroke = Stroke::new(1.0_f32, c.text);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.hover);
    v.widgets.inactive.weak_bg_fill = c.hover;
    v.widgets.inactive.bg_fill = c.field;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, c.border.gamma_multiply(0.6));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, c.text);
    v.widgets.hovered.weak_bg_fill = c.hover;
    v.widgets.hovered.bg_fill = c.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, c.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, c.text);
    v.widgets.active.weak_bg_fill = c.selection;
    v.widgets.active.bg_fill = c.selection;
    v.widgets.active.fg_stroke = Stroke::new(2.0_f32, c.text);
    v.widgets.open.weak_bg_fill = c.hover;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive, &mut v.widgets.open] {
        w.rounding = Rounding::same(6.0);
    }
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        // Labels are not selectable (no I-beam over captions); values that are useful to copy
        // opt in with `.selectable(true)`.
        s.interaction.selectable_labels = false;
        s.spacing.item_spacing = Vec2::new(10.0, 8.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(24.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
    });
}

/// Large, high-contrast checkbox: an outlined 20 px box, filled with the accent colour and a
/// bold tick when checked (egui's default box was hard to see on the dark cards).
fn check_box(ui: &mut egui::Ui, value: &mut bool, label: impl Into<String>) -> egui::Response {
    let label: String = label.into();
    let c = pal();
    let box_size = 20.0;
    let galley = (!label.is_empty()).then(|| {
        ui.painter().layout_no_wrap(label.clone(), FontId::proportional(15.0), c.text)
    });
    let text_w = galley.as_ref().map(|g| g.size().x + 8.0).unwrap_or(0.0);
    let height = galley.as_ref().map(|g| g.size().y).unwrap_or(0.0).max(box_size) + 4.0;
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(box_size + text_w, height), Sense::click());
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }
    let b = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - box_size / 2.0), Vec2::splat(box_size));
    let hovered = resp.hovered();
    if *value {
        ui.painter().rect(b, 5.0, if hovered { c.accent.gamma_multiply(0.85) } else { c.accent }, Stroke::new(2.0_f32, c.accent));
        let pts = vec![
            egui::pos2(b.left() + 4.5, b.center().y + 0.5),
            egui::pos2(b.left() + 8.5, b.bottom() - 5.0),
            egui::pos2(b.right() - 4.0, b.top() + 5.0),
        ];
        ui.painter().add(egui::Shape::line(pts, Stroke::new(2.6_f32, c.on_accent)));
    } else {
        ui.painter().rect(b, 5.0, c.field, Stroke::new(2.0_f32, if hovered { c.accent } else { c.border }));
    }
    if let Some(g) = galley {
        ui.painter().galley(egui::pos2(b.right() + 8.0, rect.center().y - g.size().y / 2.0), g, c.text);
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, &label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none().fill(pal().panel).rounding(10.0).inner_margin(Margin::same(14.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// Information page card: icon + title (+ coloured status badge on the right), then rows.
fn info_card(ui: &mut egui::Ui, icon: &str, title: &str, badge: Option<(String, Color32)>, add: impl FnOnce(&mut egui::Ui)) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon).size(18.0).color(pal().accent));
            ui.label(RichText::new(title).size(17.0).strong().color(pal().text));
            if let Some((text, color)) = badge {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| chip(ui, &text, color));
            }
        });
        ui.add_space(6.0);
        add(ui);
    });
}

/// Small rounded label tinted with `color`.
fn chip(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    egui::Frame::none()
        .fill(lerp_color(pal().panel, color, 0.18))
        .rounding(6.0)
        .inner_margin(Margin::symmetric(8.0, 3.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.5).color(color));
        })
        .response
}

/// Row: muted icon, muted label column, value (and an optional muted second line).
fn info_row(ui: &mut egui::Ui, icon: &str, label: &str, value: &str, detail: Option<&str>) {
    info_row_inner(ui, icon, label, RichText::new(value).color(pal().text), detail);
}

fn info_row_colored(ui: &mut egui::Ui, icon: &str, label: &str, value: &str, color: Color32) {
    info_row_inner(ui, icon, label, RichText::new(value).color(color), None);
}

fn info_row_inner(ui: &mut egui::Ui, icon: &str, label: &str, value: RichText, detail: Option<&str>) {
    info_row_ext(ui, icon, label, value, detail, |_| {});
}

/// Row with something extra after the value (e.g. a button).
fn info_row_ext(ui: &mut egui::Ui, icon: &str, label: &str, value: RichText, detail: Option<&str>, extra: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.add_sized([22.0, 20.0], egui::Label::new(RichText::new(icon).size(15.0).color(pal().muted)));
        ui.allocate_ui_with_layout(Vec2::new(128.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(128.0);
            ui.add(egui::Label::new(RichText::new(label).size(13.5).color(pal().muted)).truncate());
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(egui::Label::new(value.size(14.5)).wrap().selectable(true));
            if let Some(d) = detail.filter(|d| !d.is_empty()) {
                ui.add(egui::Label::new(RichText::new(d).size(12.5).color(pal().muted)).wrap().selectable(true));
            }
        });
        extra(ui);
    });
    ui.add_space(2.0);
}

fn heading(ui: &mut egui::Ui, s: impl Into<String>) {
    ui.label(RichText::new(s.into()).size(24.0).strong().color(pal().text));
    ui.add_space(6.0);
}

fn primary_button(ui: &mut egui::Ui, text: impl Into<String>, size: Vec2) -> egui::Response {
    ui.add_sized(size, egui::Button::new(RichText::new(text.into()).size(18.0).strong().color(pal().on_accent)).fill(pal().accent))
}

fn open_dir_or_warn(path: &Path) {
    if !winutil::open_folder(path) {
        winutil::message_async(fmt(&t(228), &[&path.display()]), "Project Paradise 2", Icon::Error);
    }
}

/// Makes the selected profile's game the "current game" for updates and the mod browser.
fn apply_profile_paths(p: &GameProfile) {
    if p.is_tdu2() {
        crate::db::update(|d| {
            d.Usersettings.Gamedirectory = p.Basedir.clone();
            d.Usersettings.ExePath = p.Gamepath.clone();
            d.Usersettings.Packedgame = p.Build == BUILD_PACKED;
            d.Usersettings.IsSteambuild = p.SteamBuild;
        });
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(pal().bg).to_array()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Window close / Alt+F4 (the borderless window has no system menu, so handle the keys too).
        let alt_f4 = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::F4));
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested || alt_f4 {
            if close_requested && state::status().game_running {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            crate::game::close_or_hide();
        }
        if let Some(req) = lock(&state::NAV).take() {
            match req {
                NavRequest::LauncherUpdate => self.go(View::LauncherUpdate),
            }
        }
        // Follow the Windows light/dark setting while "System" is selected.
        if self.prefs.theme == crate::theme::THEME_SYSTEM && self.theme_poll.elapsed() > std::time::Duration::from_secs(3) {
            self.theme_poll = std::time::Instant::now();
            let light = crate::theme::system_prefers_light();
            if light != crate::theme::is_light() {
                crate::theme::set_light(light);
                style(ctx);
            }
        }
        self.sidebar(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(pal().bg).inner_margin(Margin { left: 24.0, right: 24.0, top: 8.0, bottom: 16.0 }))
            .show(ctx, |ui| {
                self.title_bar(ui, ctx);
                egui::ScrollArea::both().auto_shrink([false, false]).id_salt(format!("{:?}", self.view)).show(ui, |ui| {
                    match self.view {
                        View::Home => self.home(ui),
                        View::Settings => self.settings(ui, ctx),
                        View::Profiles => self.profiles(ui),
                        View::ProfileEdit => self.profile_edit(ui),
                        View::Service => self.service(ui),
                        View::Info => self.info(ui, ctx),
                        View::About => self.about(ui),
                        View::GameUpdate => self.game_update(ui),
                        View::LauncherUpdate => self.launcher_update(ui),
                        View::ModBrowser => self.mod_browser(ui, ctx),
                        View::ModDetail(i) => self.mod_detail(ui, ctx, i),
                        View::InstalledMods => self.installed_mods(ui),
                    }
                });
            });
        self.toast(ctx);
        self.first_run_dialog(ctx);
        self.cloud_dialogs(ctx);
        resize_edges(ctx);
        if self.prefs_dirty && !ctx.input(|i| i.pointer.any_down()) {
            self.prefs_dirty = false;
            crate::theme::save(&self.prefs);
        }
        // Keep progress views lively while workers run.
        if lock(&UPDATE_UI).running || lock(&INSTALL).running {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

// ============================================================================ chrome

impl App {
    /// First start inside a game folder: offer to add the game found next to the launcher.
    fn first_run_dialog(&mut self, ctx: &egui::Context) {
        let Some((path, _)) = self.first_run.clone() else { return };
        // Profiles load in the background: never offer a game that already has a profile.
        let known = state::profiles().iter().any(|p| p.Gamepath.eq_ignore_ascii_case(&path));
        if known {
            self.first_run = None;
            return;
        }
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("first_run_dim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.allocate_rect(screen, Sense::click_and_drag());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(150));
        });
        let mut action = 0; // 1 add, 2 customise, 3 later
        egui::Area::new(egui::Id::new("first_run")).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            egui::Frame::none()
                .fill(pal().panel)
                .stroke(Stroke::new(1.5_f32, pal().accent))
                .rounding(12.0)
                .inner_margin(Margin::same(22.0))
                .show(ui, |ui| {
                    ui.set_width((screen.width() - 120.0).clamp(320.0, 560.0));
                    ui.label(RichText::new(format!("🎮  {}", t(275))).size(22.0).strong().color(pal().accent));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(t(276)).wrap());
                    ui.add_space(4.0);
                    egui::Frame::none().fill(pal().field).rounding(6.0).inner_margin(Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(&path).monospace().color(pal().muted)).wrap());
                    });
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(RichText::new(t(277)).strong()).wrap());
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(t(278));
                        if let Some((_, name)) = self.first_run.as_mut() {
                            ui.add(egui::TextEdit::singleline(name).desired_width(220.0));
                        }
                    });
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        let add = egui::Button::new(RichText::new(t(279)).strong().color(pal().on_accent)).fill(pal().accent).min_size(Vec2::new(150.0, 34.0));
                        if ui.add(add).clicked() {
                            action = 1;
                        }
                        if ui.add(egui::Button::new(t(280)).min_size(Vec2::new(0.0, 34.0))).clicked() {
                            action = 2;
                        }
                        if ui.add(egui::Button::new(t(281)).min_size(Vec2::new(0.0, 34.0))).clicked() {
                            action = 3;
                        }
                    });
                });
        });
        if action == 0 {
            return;
        }
        let (path, name) = self.first_run.take().unwrap_or_default();
        let mut e = ProfileEdit::new();
        e.name = if name.trim().is_empty() { "TDU2".into() } else { name };
        e.path = path;
        e.inspect();
        match action {
            1 => {
                if save_profile(&mut e) {
                    self.go(View::Home);
                } else {
                    // Keep the data and let the user fix it in the editor.
                    self.edit = e;
                    self.go(View::ProfileEdit);
                }
            }
            2 => {
                self.edit = e;
                self.go(View::ProfileEdit);
            }
            _ => {}
        }
    }

    /// Cloud dialogs: a save that was not uploaded (no connection) and the "cloud not
    /// reachable" warning before the game starts.
    fn cloud_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(slot) = &self.play_check {
            let result = *lock(slot);
            if let Some(reachable) = result {
                self.play_check = None;
                if reachable {
                    crate::game::run_game();
                } else {
                    self.offline_dialog = Some(false);
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        if let Some(mut dont_show) = self.offline_dialog {
            let mut action = 0; // 1 play, 2 cancel
            modal(ctx, "offline_play", &format!("☁  {}", t(371)), pal().orange, |ui| {
                ui.add(egui::Label::new(t(372)).wrap());
                ui.add_space(8.0);
                check_box(ui, &mut dont_show, t(373));
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(egui::Button::new(RichText::new(t(374)).strong().color(pal().on_accent)).fill(pal().accent).min_size(Vec2::new(150.0, 34.0))).clicked() {
                        action = 1;
                    }
                    if ui.add(egui::Button::new(t(375)).min_size(Vec2::new(0.0, 34.0))).clicked() {
                        action = 2;
                    }
                });
            });
            self.offline_dialog = Some(dont_show);
            if action != 0 {
                if dont_show {
                    crate::cloud::set_offline_warning(false);
                }
                self.offline_dialog = None;
                if action == 1 {
                    crate::game::run_game();
                }
            }
        }
        if self.sync_prompt.is_none() {
            self.sync_prompt = lock(&crate::cloud::CLOUD).prompt.take();
        }
        let Some(prompt) = self.sync_prompt.clone() else { return };
        let (conflict, since) = match &prompt {
            crate::cloud::SyncPrompt::Pending { since } => (false, since.clone()),
            crate::cloud::SyncPrompt::PendingConflict { since } => (true, since.clone()),
        };
        let mut action = 0; // 1 upload, 2 open cloud page, 3 later
        modal(ctx, "cloud_pending", &format!("☁  {}", t(366)), if conflict { pal().red } else { pal().orange }, |ui| {
            ui.add(egui::Label::new(fmt(&t(if conflict { 370 } else { 367 }), &[&since])).wrap());
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                let primary = |text: String| egui::Button::new(RichText::new(text).strong().color(pal().on_accent)).fill(pal().accent).min_size(Vec2::new(150.0, 34.0));
                if !conflict && ui.add(primary(t(368))).on_hover_text(t(379)).clicked() {
                    action = 1;
                }
                let open = if conflict { ui.add(primary(t(369))) } else { ui.add(egui::Button::new(t(369)).min_size(Vec2::new(0.0, 34.0))) };
                if open.clicked() {
                    action = 2;
                }
                if ui.add(egui::Button::new(t(281)).min_size(Vec2::new(0.0, 34.0))).clicked() {
                    action = 3;
                }
            });
        });
        match action {
            1 => {
                self.sync_prompt = None;
                if lock(&crate::cloud::CLOUD).logged_in {
                    crate::cloud::upload();
                } else {
                    // Log in first (auto-login), then upload from the Service page.
                    self.go(View::Service);
                }
            }
            2 => {
                self.sync_prompt = None;
                self.go(View::Service);
            }
            3 => self.sync_prompt = None,
            _ => {}
        }
    }

    /// In-window notification (automatic cloud sync), top right, 12 s or until closed.
    fn toast(&mut self, ctx: &egui::Context) {
        let Some((text, ok, age)) = lock(&state::TOAST).as_ref().map(|t| (t.text.clone(), t.ok, t.since.elapsed())) else { return };
        if age > std::time::Duration::from_secs(12) {
            *lock(&state::TOAST) = None;
            return;
        }
        let color = if ok { pal().green } else { pal().orange };
        egui::Area::new(egui::Id::new("toast")).anchor(egui::Align2::RIGHT_TOP, [-20.0, 48.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::none()
                .fill(lerp_color(pal().bg, color, 0.22))
                .stroke(Stroke::new(1.5_f32, color))
                .rounding(10.0)
                .inner_margin(Margin::symmetric(14.0, 10.0))
                .show(ui, |ui| {
                    ui.set_width(380.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if ok { "☁ ✔" } else { "☁ ⚠" }).size(18.0).color(color));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                *lock(&state::TOAST) = None;
                            }
                        });
                    });
                    ui.add(egui::Label::new(RichText::new(&text).size(14.0).color(pal().text)).wrap());
                });
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
    fn title_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click_and_drag());
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if resp.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if resp.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let btn = Vec2::new(36.0, 26.0);
        let close_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - btn.x, rect.top() + 4.0), btn);
        let max_rect = close_rect.translate(Vec2::new(-btn.x - 6.0, 0.0));
        let min_rect = max_rect.translate(Vec2::new(-btn.x - 6.0, 0.0));
        if ui.put(min_rect, egui::Button::new("—").frame(false)).on_hover_text(t(201)).clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        let (icon, tip_id) = if maximized { ("❐", 261) } else { ("☐", 260) };
        if ui.put(max_rect, egui::Button::new(RichText::new(icon).size(16.0)).frame(false)).on_hover_text(t(tip_id)).clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        if ui.put(close_rect, egui::Button::new(RichText::new("×").size(22.0).color(pal().red)).frame(false)).on_hover_text(t(7)).clicked() {
            crate::game::close_or_hide();
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        // k: 1 = expanded, 0 = collapsed to icons; animated when the user toggles it.
        let k = ctx.animate_bool_with_time(egui::Id::new("sidebar_expanded"), !self.prefs.sidebar_collapsed, 0.22);
        let compact = k < 0.5;
        let width = 76.0 + (232.0 - 76.0) * k;
        egui::SidePanel::left("nav")
            .exact_width(width)
            .resizable(false)
            .frame(egui::Frame::none().fill(pal().sidebar).inner_margin(Margin::symmetric(8.0 + 8.0 * k, 10.0)))
            .show(ctx, |ui| {
                // Collapse / expand toggle.
                let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
                let x = row.center().x + (row.right() - 15.0 - row.center().x) * k;
                let btn = egui::Rect::from_center_size(egui::pos2(x, row.center().y), Vec2::splat(30.0));
                let resp = ui.interact(btn, egui::Id::new("sidebar_toggle"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().rect_filled(btn, 6.0, pal().hover);
                }
                let fg = if resp.hovered() { pal().accent } else { pal().muted };
                ui.painter().text(btn.center(), egui::Align2::CENTER_CENTER, if self.prefs.sidebar_collapsed { "»" } else { "«" }, FontId::proportional(22.0), fg);
                if resp.on_hover_text(t(if self.prefs.sidebar_collapsed { 264 } else { 263 })).clicked() {
                    self.prefs.sidebar_collapsed = !self.prefs.sidebar_collapsed;
                    crate::theme::save(&self.prefs);
                }

                let logo_side = 54.0 + (160.0 - 54.0) * k;
                let (r, drag) = ui.allocate_exact_size(Vec2::new(ui.available_width(), logo_side + 6.0), Sense::click_and_drag());
                if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                let logo_rect = egui::Rect::from_center_size(r.center(), Vec2::splat(logo_side));
                // The logo has transparent palms and a white ring text: give it a dark disc in light mode.
                if crate::theme::is_light() {
                    ui.painter().circle_filled(logo_rect.center(), logo_side * 0.52, crate::theme::DARK.bg);
                }
                egui::Image::from_texture(egui::load::SizedTexture::from_handle(&self.logo)).paint_at(ui, logo_rect);
                ui.add_space(8.0);

                // Footer (avatar, version) keeps a fixed place at the bottom; the categories
                // between logo and footer scroll when the window is too low for them.
                let (name, rev, working) = {
                    let s = state::status();
                    (s.discord_name.clone(), s.discord_avatar_rev, s.working)
                };
                let footer_h = 8.0
                    + 58.0 // Exit + line
                    + if compact { 18.0 } else { 40.0 }
                    + if working { 30.0 } else { 0.0 }
                    + if name.is_empty() { 0.0 } else { 70.0 };
                let avail = ui.available_rect_before_wrap();
                let split = (avail.bottom() - footer_h).max(avail.top());
                let nav_rect = egui::Rect::from_min_max(avail.min, egui::pos2(avail.right(), split));
                let foot_rect = egui::Rect::from_min_max(egui::pos2(avail.left(), split), avail.max);

                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(nav_rect), |ui| {
                    egui::ScrollArea::vertical().id_salt("nav_scroll").auto_shrink([false, false]).show(ui, |ui| {
                        let items: [(&str, usize, View); 6] = [
                            ("🏠", 1, View::Home),
                            ("⚙", 2, View::Settings),
                            ("🎮", 3, View::Profiles),
                            ("☁", 4, View::Service),
                            ("ℹ", 5, View::Info),
                            ("👥", 6, View::About),
                        ];
                        for (icon, text, v) in items {
                            let selected = self.view == v
                                || (v == View::Profiles && self.view == View::ProfileEdit)
                                || (v == View::Profiles
                                    && matches!(self.view, View::ModBrowser | View::ModDetail(_) | View::InstalledMods | View::GameUpdate));
                            if nav_item(ui, icon, &t(text), selected, k, pal().accent).clicked() {
                                self.go(v);
                            }
                        }
                    });
                });

                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(foot_rect).layout(egui::Layout::bottom_up(egui::Align::Min)), |ui| {
                    ui.set_clip_rect(foot_rect.intersect(ui.clip_rect()));
                    let year = winutil::local_time().year;
                    if compact {
                        ui.label(RichText::new(format!("v{LAUNCHER_VERSION}")).size(10.0).color(pal().muted)).on_hover_text(fmt(&t(338), &[&crate::constants::BUILD_DATE]));
                    } else {
                        ui.add(egui::Label::new(RichText::new(format!("v{LAUNCHER_VERSION} (Rust) · {}", crate::constants::BUILD_DATE)).size(11.0).color(pal().muted)).truncate())
                            .on_hover_text(fmt(&t(338), &[&crate::constants::BUILD_DATE]));
                        ui.add(egui::Label::new(RichText::new(format!("© 2022 - {year} Project Paradise 2")).size(11.0).color(pal().muted)).truncate());
                    }
                    ui.add_space(4.0);
                    if working {
                        ui.spinner();
                    }
                    if !name.is_empty() {
                        if self.avatar.as_ref().map(|(r, _)| *r) != Some(rev) {
                            if let Some(img) = state::status().discord_avatar.clone() {
                                self.avatar = Some((rev, ctx.load_texture("avatar", img, egui::TextureOptions::LINEAR)));
                            }
                        }
                        ui.add_space(4.0);
                        // Own fixed-height row: `horizontal` inside a bottom-up layout overlapped the footer.
                        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 40.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if compact {
                                ui.add_space(((ui.available_width() - 36.0) / 2.0).max(0.0));
                            }
                            if let Some((_, tex)) = &self.avatar {
                                let r = ui.add(egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex)).fit_to_exact_size(Vec2::splat(36.0)).rounding(18.0));
                                if compact {
                                    r.on_hover_text(&name);
                                }
                            }
                            if !compact {
                                ui.add(egui::Label::new(RichText::new(&name).size(15.0).strong()).truncate());
                            }
                        });
                        ui.add_space(4.0);
                    }
                    ui.separator();
                    // Exit stays fixed above the footer line, outside the scrolling categories.
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 42.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        if nav_item(ui, "🚪", &t(7), false, k, pal().red).on_hover_text(t(339)).clicked() {
                            crate::game::close_launcher();
                        }
                    });
                });
            });
    }
}

/// Sidebar entry: icon + label. Hover lights the row and shows an accent bar so it is clear
/// which category will open. `k` is the sidebar expansion (0 = icons only, 1 = full width):
/// the icon slides from the centre to the left and the label fades in; collapsed, the label
/// is shown as a tooltip.
fn nav_item(ui: &mut egui::Ui, icon: &str, label: &str, selected: bool, k: f32, color: Color32) -> egui::Response {
    let c = pal();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
    let hovered = resp.hovered();
    let fill = if selected {
        c.panel
    } else if hovered {
        c.hover
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, fill);
    if selected || hovered {
        let bar = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.top() + 8.0), Vec2::new(4.0, rect.height() - 16.0));
        painter.rect_filled(bar, 2.0, if selected { color } else { color.gamma_multiply(0.6) });
    }
    let fg = if selected || hovered { color } else { c.text };
    let icon_x = rect.center().x + (rect.left() + 26.0 - rect.center().x) * k;
    painter.text(egui::pos2(icon_x, rect.center().y), egui::Align2::CENTER_CENTER, icon, FontId::proportional(20.0 - k), fg);
    let fade = ((k - 0.4) / 0.6).clamp(0.0, 1.0);
    if fade > 0.0 {
        let text_color = if selected || hovered || color == c.red { color } else { c.text };
        painter.with_clip_rect(rect.intersect(painter.clip_rect())).text(
            egui::pos2(rect.left() + 48.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(17.0),
            text_color.gamma_multiply(fade),
        );
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if k < 0.5 {
        resp.on_hover_text(label)
    } else {
        resp
    }
}

/// The borderless window can be resized by dragging its edges and corners.
fn resize_edges(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let r = ctx.screen_rect();
    let m = 6.0;
    let (l, rt, tp, bt) = (pos.x - r.left() < m, r.right() - pos.x < m, pos.y - r.top() < m, r.bottom() - pos.y < m);
    let dir = match (l, rt, tp, bt) {
        (true, _, true, _) => Some((D::NorthWest, egui::CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((D::NorthEast, egui::CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((D::SouthWest, egui::CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((D::SouthEast, egui::CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((D::West, egui::CursorIcon::ResizeWest)),
        (_, true, ..) => Some((D::East, egui::CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((D::North, egui::CursorIcon::ResizeNorth)),
        (.., true) => Some((D::South, egui::CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

// ============================================================================ pages

impl App {
    fn home(&mut self, ui: &mut egui::Ui) {
        // Title with the server status on the right (click to refresh).
        let (lamp, text) = match &state::status().server {
            Fetch::Ready(s) => (pal().green, format!("{}{}", t(115), s.playercount)),
            Fetch::Failed => (pal().red, t(116)),
            Fetch::Loading => (pal().muted, "…".to_string()),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(t(1)).size(24.0).strong().color(pal().text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let pill = egui::Frame::none()
                    .fill(pal().panel)
                    .rounding(16.0)
                    .inner_margin(Margin::symmetric(12.0, 6.0))
                    .show(ui, |ui| {
                        // The pill sits in a right-to-left row: add the text first, then the dot,
                        // so it reads "● text" and the frame stays as small as its content.
                        ui.add(egui::Label::new(RichText::new(text).size(14.0)).selectable(false));
                        ui.add_space(4.0);
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 5.0, lamp);
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if pill.on_hover_text(t(8)).clicked() {
                    crate::startup::refresh_home();
                    crate::startup::reload_profiles();
                }
            });
        });
        ui.add_space(10.0);
        self.play_card(ui);
        ui.add_space(12.0);
        self.news_card(ui);
    }

    /// Profile choice, game info and Play / Force Quit – the main action, at the top.
    fn play_card(&mut self, ui: &mut egui::Ui) {
        let profiles: Vec<GameProfile> = state::profiles().clone();
        card(ui, |ui| {
            if profiles.is_empty() {
                ui.label(t(140));
                if ui.button(t(18)).on_hover_text(t(398)).clicked() {
                    self.edit = ProfileEdit::new();
                    self.go(View::ProfileEdit);
                }
                return;
            }
            let (can_run, running, started) = {
                let s = state::status();
                (s.can_run, s.game_running, s.game_started)
            };
            let mut sel = crate::db::get(|d| d.Usersettings.SelectedProfile).clamp(0, profiles.len() as i32 - 1) as usize;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(t(3)).size(12.0).color(pal().muted));
                    let before = sel;
                    ui.add_enabled_ui(!running, |ui| {
                        select_box(ui, "profile", 300.0, 320.0, profiles[sel].Profilename.as_str(), |ui| {
                            for (i, p) in profiles.iter().enumerate() {
                                ui.selectable_value(&mut sel, i, &p.Profilename);
                            }
                        })
                        .on_hover_text(t(356));
                    });
                    if sel != before || crate::db::get(|d| d.Usersettings.SelectedProfile) as usize != sel {
                        crate::db::update(|d| d.Usersettings.SelectedProfile = sel as i32);
                        if let Some(p) = state::current_profile() {
                            apply_profile_paths(&p);
                        }
                    }
                    let p = &profiles[sel];
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if running {
                            let secs = started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
                            let time = if secs >= 3600 {
                                format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
                            } else {
                                format!("{:02}:{:02}", secs / 60, secs % 60)
                            };
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 4.0, pal().green);
                            ui.add_space(4.0);
                            ui.label(RichText::new(fmt(&t(286), &[&time])).size(13.0).color(pal().green));
                            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                        } else {
                            let expected = if p.Gametype == profile::GT_TDU1 { "MC 1.66 A" } else { "TDU2 DLC2 v034" };
                            ui.label(RichText::new(format!("{} · {} · ", profile::gametype_name(p.Gametype), profile::build_name(p.Build))).size(13.0).color(pal().muted));
                            let version = if p.Version.is_empty() { "?" } else { p.Version.as_str() };
                            ui.label(RichText::new(version).size(13.0).color(if p.Version == expected { pal().green } else { pal().orange }));
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if running {
                        ui.add_enabled(false, egui::Button::new(RichText::new(t(0)).size(18.0)).min_size(Vec2::new(180.0, 48.0)));
                        let quit = egui::Button::new(RichText::new(t(284)).size(16.0).strong().color(Color32::WHITE)).fill(pal().red).min_size(Vec2::new(150.0, 48.0));
                        if ui.add(quit).on_hover_text(t(285)).clicked() && winutil::ask(&t(285), "Project Paradise 2") {
                            crate::game::kill_game();
                        }
                    } else if self.play_check.is_some() {
                        ui.spinner();
                        ui.label(RichText::new(t(376)).color(pal().muted));
                    } else if can_run {
                        if primary_button(ui, t(0), Vec2::new(200.0, 48.0)).clicked() {
                            if crate::cloud::has_account() && crate::cloud::offline_warning_enabled() {
                                let slot = Arc::new(Mutex::new(None));
                                let out = slot.clone();
                                std::thread::spawn(move || {
                                    *lock(&out) = Some(crate::cloud::check_reachable_blocking().unwrap_or(true));
                                    state::repaint();
                                });
                                self.play_check = Some(slot);
                            } else {
                                crate::game::run_game();
                            }
                        }
                    } else {
                        ui.spinner();
                        ui.label(RichText::new(t(204)).color(pal().muted));
                    }
                });
            });
        });
    }

    /// News with its navigation in the header; the text fills the rest of the page.
    fn news_card(&mut self, ui: &mut egui::Ui) {
        let news = match &state::status().news {
            Fetch::Ready(n) => Some(n.clone()),
            _ => None,
        };
        card(ui, |ui| {
            let count = news.as_ref().map_or(0, |n| n.len());
            ui.horizontal(|ui| {
                ui.label(RichText::new(t(287)).size(13.0).strong().color(pal().muted));
                if count > 1 {
                    self.news_index = self.news_index.min(count - 1);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(self.news_index + 1 < count, egui::Button::new("▶")).clicked() {
                            self.news_index += 1;
                        }
                        ui.label(RichText::new(format!("{} / {}", self.news_index + 1, count)).color(pal().muted));
                        if ui.add_enabled(self.news_index > 0, egui::Button::new("◀")).clicked() {
                            self.news_index -= 1;
                        }
                    });
                }
            });
            ui.add_space(2.0);
            match news {
                None => {
                    ui.spinner();
                }
                Some(n) if n.is_empty() => {
                    ui.label(RichText::new(t(202)).size(20.0).strong());
                    ui.label(t(203));
                }
                Some(n) => {
                    self.news_index = self.news_index.min(n.len() - 1);
                    let cur = &n[self.news_index];
                    let date = cur.Date.get(..10).unwrap_or(&cur.Date);
                    ui.add(egui::Label::new(RichText::new(&cur.Title).size(20.0).strong().color(pal().accent)).wrap());
                    ui.label(RichText::new(date).size(12.0).color(pal().muted));
                    ui.add_space(6.0);
                    let h = (ui.ctx().screen_rect().height() - 380.0).max(140.0);
                    egui::ScrollArea::vertical().max_height(h).id_salt("news").show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(cur.Content.replace("\r\n", "\n")).size(15.0));
                    });
                }
            }
        });
    }

    fn settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        heading(ui, t(2));
        let mut s = crate::db::get(|d| d.Usersettings.clone());
        let label_w = 190.0;

        section(ui, "⚙", &t(340), &t(341), |ui| {
            settings_grid(ui, "set_general", label_w, |ui| {
                ui.label(t(13));
                if check_box(ui, &mut s.DiscordRPC, "").on_hover_text(tip(0)).changed() {
                    crate::db::update(|d| d.Usersettings.DiscordRPC = s.DiscordRPC);
                    if s.DiscordRPC {
                        crate::discord::init();
                        crate::discord::set(crate::discord::Presence::Start);
                    } else {
                        crate::discord::stop();
                    }
                }
                ui.end_row();
                ui.label(t(16));
                let mut lid = s.LangId.clamp(0, crate::lang::DISPLAY_NAMES.len() as i32 - 1) as usize;
                let before = lid;
                let name = |i: usize| if i == 15 { "Chinese" } else { crate::lang::DISPLAY_NAMES[i] };
                // Tall enough for every language without scrolling.
                select_box(ui, "lang", 240.0, 460.0, name(lid), |ui| {
                    for i in 0..crate::lang::DISPLAY_NAMES.len() {
                        ui.selectable_value(&mut lid, i, name(i));
                    }
                })
                .on_hover_text(tip(3));
                if lid != before {
                    crate::db::update(|d| d.Usersettings.LangId = lid as i32);
                    self.sync_fonts(ctx);
                }
                ui.end_row();
                ui.label(t(17));
                let mut audio = self.audio.unwrap_or(AudioMode::DirectSound);
                let before = audio;
                let aname = |a: AudioMode| match a {
                    AudioMode::DirectSound => t(223),
                    AudioMode::XAudio2 => t(224),
                };
                select_box(ui, "audio", 240.0, 200.0, aname(audio), |ui| {
                    ui.selectable_value(&mut audio, AudioMode::DirectSound, aname(AudioMode::DirectSound));
                    ui.selectable_value(&mut audio, AudioMode::XAudio2, aname(AudioMode::XAudio2));
                })
                .on_hover_text(tip(4));
                if audio != before {
                    registry::set_audio_mode(audio);
                    self.audio = Some(registry::audio_mode());
                }
                ui.end_row();
            });
        });

        section(ui, "🌐", &t(342), &t(343), |ui| {
            settings_grid(ui, "set_network", label_w, |ui| {
                ui.label(t(15));
                if check_box(ui, &mut s.UpnpWorker, "").on_hover_text(tip(2)).changed() {
                    crate::db::update(|d| d.Usersettings.UpnpWorker = s.UpnpWorker);
                    if !s.UpnpWorker {
                        std::thread::spawn(crate::nat::remove_mapping);
                    }
                }
                ui.end_row();
            });
        });

        section(ui, "🎨", &t(344), &t(345), |ui| {
            settings_grid(ui, "set_look", label_w, |ui| {
                ui.label(t(246));
                let mut theme = self.prefs.theme;
                let names: Vec<String> = crate::theme::THEME_NAMES.iter().map(|&id| t(id)).collect();
                select_box(ui, "theme", 240.0, 260.0, names[theme as usize].clone(), |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut theme, i as u8, n.clone());
                    }
                })
                .on_hover_text(t(350));
                if theme != self.prefs.theme {
                    self.prefs.theme = theme;
                    crate::theme::save(&self.prefs);
                    crate::theme::apply(theme);
                    style(ctx);
                }
                ui.end_row();
                ui.label(t(253));
                let mut scale = self.prefs.text_scale;
                select_box(ui, "text_scale", 240.0, 260.0, format!("{:.0} %", scale * 100.0), |ui| {
                    for s in crate::theme::TEXT_SCALES {
                        ui.selectable_value(&mut scale, s, format!("{:.0} %", s * 100.0));
                    }
                })
                .on_hover_text(t(351));
                if (scale - self.prefs.text_scale).abs() > 0.001 {
                    self.prefs.text_scale = scale;
                    crate::theme::save(&self.prefs);
                    ctx.set_zoom_factor(scale);
                }
                ui.end_row();
                ui.label(t(265)).on_hover_text(t(354));
                ui.horizontal_wrapped(|ui| {
                    use crate::theme::ACCENTS;
                    let current = self.prefs.accent.unwrap_or(ACCENTS[0].1);
                    let mut chosen: Option<[u8; 3]> = None;
                    for (name, rgb) in ACCENTS {
                        let shown = crate::theme::adjust_accent(rgb, crate::theme::is_light());
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        if current == rgb {
                            ui.painter().circle_stroke(r.center(), 13.0, Stroke::new(2.5_f32, pal().text));
                        } else if resp.hovered() {
                            ui.painter().circle_stroke(r.center(), 13.0, Stroke::new(1.5_f32, pal().muted));
                        }
                        ui.painter().circle_filled(r.center(), 10.0, shown);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(t(name)).clicked() {
                            chosen = Some(rgb);
                        }
                    }
                    ui.add_space(6.0);
                    let mut custom = current;
                    egui::color_picker::color_edit_button_srgb(ui, &mut custom).on_hover_text(t(266));
                    let dragged = custom != current;
                    if dragged {
                        chosen = Some(custom);
                    }
                    if let Some(rgb) = chosen.filter(|c| *c != current) {
                        self.prefs.accent = if rgb == ACCENTS[0].1 { None } else { Some(rgb) };
                        // The picker changes the colour on every frame of a drag: apply it live,
                        // write launcher_ui.json once the mouse button is released.
                        if dragged {
                            self.prefs_dirty = true;
                        } else {
                            crate::theme::save(&self.prefs);
                        }
                        crate::theme::set_accent(self.prefs.accent);
                        style(ctx);
                    }
                });
                ui.end_row();
            });
        });

        section(ui, "📝", &t(346), &t(347), |ui| {
            settings_grid(ui, "set_diag", label_w, |ui| {
                ui.label(t(205));
                ui.horizontal(|ui| {
                    if check_box(ui, &mut s.Launcherlogging, "").on_hover_text(t(353)).changed() {
                        crate::db::update(|d| d.Usersettings.Launcherlogging = s.Launcherlogging);
                    }
                    ui.add_space(8.0);
                    if ui.button(format!("📂 {}", t(30))).on_hover_text(t(207)).clicked() {
                        open_dir_or_warn(&DOCUMENTS_FOLDER.join("Log"));
                    }
                });
                ui.end_row();
            });
        });

        section(ui, "🚀", &t(348), &t(349), |ui| {
            ui.horizontal_wrapped(|ui| {
                let checking = matches!(lock(&crate::selfupdate::STATE).check, crate::selfupdate::Check::Checking);
                if ui.add_enabled(!checking, egui::Button::new(format!("⟳ {}", t(254)))).on_hover_text(t(355)).clicked() {
                    crate::selfupdate::check(true, true);
                }
                if checking {
                    ui.spinner();
                }
                ui.add_space(12.0);
                if check_box(ui, &mut s.Autoupdatecheck, t(352)).on_hover_text(tip(1)).changed() {
                    crate::db::update(|d| d.Usersettings.Autoupdatecheck = s.Autoupdatecheck);
                }
            });
            ui.label(RichText::new(format!("{} · {}", fmt(&t(262), &[&LAUNCHER_VERSION]), fmt(&t(338), &[&crate::constants::BUILD_DATE]))).color(pal().muted));
        });
    }

    fn profiles(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(3));
        if ui.button(t(18)).on_hover_text(tip(5)).clicked() {
            self.edit = ProfileEdit::new();
            self.go(View::ProfileEdit);
        }
        ui.add_space(6.0);
        let list = state::profiles().clone();
        let mut delete = None;
        for (i, p) in list.iter().enumerate() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&p.Profilename).size(18.0).strong().color(pal().accent));
                        ui.label(
                            RichText::new(format!(
                                "{} – {}{} – {}",
                                profile::gametype_name(p.Gametype),
                                profile::build_name(p.Build),
                                if p.SteamBuild { " (Steam)" } else { "" },
                                p.ProductVersion
                            ))
                            .color(pal().muted),
                        );
                        ui.label(RichText::new(&p.Gamepath).size(12.0).color(pal().muted));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(RichText::new("🗑").color(pal().red)).on_hover_text(t(208)).clicked() {
                            delete = Some(i);
                        }
                        if ui.button("✏").on_hover_text(t(20)).clicked() {
                            crate::db::update(|d| d.Usersettings.SelectedProfile = i as i32);
                            apply_profile_paths(p);
                            self.edit = ProfileEdit::from_profile(p);
                            self.go(View::ProfileEdit);
                        }
                    });
                });
            });
            ui.add_space(6.0);
        }
        if let Some(i) = delete {
            let name = &list[i].Profilename;
            if winutil::ask(&fmt(&t(209), &[name]), "Project Paradise 2") {
                let _ = std::fs::remove_file(profile::profile_file(name));
                crate::startup::reload_profiles();
            }
        }
    }

    fn profile_edit(&mut self, ui: &mut egui::Ui) {
        let e = &mut self.edit;
        let title = match &e.original_name {
            Some(n) => format!("{} ({n})", t(20)),
            None => t(19),
        };
        heading(ui, title);
        let gt = e.gametype();
        let is_tdu2 = gt == GT_TDU2 || gt == GT_TDU2DEV;
        let label_w = 150.0;

        // 1) Game: profile name, exe, start arguments
        section(ui, "🎮", &t(404), &t(405), |ui| {
            settings_grid(ui, "pe_game", label_w, |ui| {
                ui.label(t(21));
                ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(380.0));
                ui.end_row();
                ui.label(t(29));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut e.path).desired_width(380.0).interactive(false));
                    if ui.button("📂 …").on_hover_text(tip(12)).clicked() {
                        let dir = registry::get_path();
                        let picked = rfd::FileDialog::new()
                            .set_title(t(41))
                            .set_directory(dir)
                            .add_filter("TestDrive Games", &["exe"])
                            .pick_file();
                        if let Some(p) = picked {
                            e.path = p.to_string_lossy().to_string();
                            e.inspect();
                        }
                    }
                });
                ui.end_row();
                if gt != profile::GT_NONE || !e.path.is_empty() {
                    ui.label(t(22));
                    ui.add(egui::TextEdit::singleline(&mut e.args).desired_width(380.0));
                    ui.end_row();
                }
            });
        });

        let mut next = None;
        if !e.path.is_empty() {
            // 2) What was read from the exe
            section(ui, "🔍", &t(406), &t(407), |ui| {
                let expected = if gt == GT_TDU1 { "MC 1.66 A" } else { "TDU2 DLC2 v034" };
                match &e.version {
                    Some(v) => {
                        let ok = v.product_version == expected;
                        let value = RichText::new(&v.product_version).color(if ok { pal().green } else { pal().red });
                        let note = (!ok).then(|| t(40).trim().to_string());
                        info_row_inner(ui, "🏷", &t(399), value, note.as_deref());
                        info_row(ui, "🔧", &t(400), &v.file_version, None);
                    }
                    None => {
                        ui.label(RichText::new(format!("✖ {}", t(210))).color(pal().red));
                    }
                }
                info_row(ui, "📁", &t(401), &e.base_dir(), None);
                let size = *lock(&e.size);
                info_row(ui, "💾", &t(402), &size.map(|s| crate::net::format_file_size(s as i64)).unwrap_or_else(|| "…".into()), None);
                let kind = match gt {
                    GT_TDU1 => "TDU1 · Packed · Standalone".to_string(),
                    GT_TDU2 | GT_TDU2DEV => format!("TDU2 · {} · {}", profile::build_name(e.build), if e.steam { "Steam" } else { "Standalone" }),
                    _ => "?".to_string(),
                };
                info_row(ui, "🧩", &t(403), &kind, None);
            });

            // 3) Options applied at game start
            section(ui, "⚡", &t(408), &t(409), |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(t(410)).strong().color(pal().muted));
                        check_box(ui, &mut e.laa, t(23)).on_hover_text(tip(6));
                        check_box(ui, &mut e.cores, t(24)).on_hover_text(tip(7));
                        check_box(ui, &mut e.prio, t(25)).on_hover_text(tip(8));
                    });
                    if is_tdu2 {
                        ui.add_space(48.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(t(411)).strong().color(pal().muted));
                            check_box(ui, &mut e.dirt, t(26)).on_hover_text(tip(9));
                            check_box(ui, &mut e.damage, t(27)).on_hover_text(tip(10));
                            check_box(ui, &mut e.online, t(28)).on_hover_text(tip(11));
                        });
                    }
                });
            });

            // 4) Tools
            section(ui, "🛠", &t(412), &t(413), |ui| {
                ui.horizontal_wrapped(|ui| {
                    let base = PathBuf::from(e.base_dir());
                    if ui.button(format!("📂 {}", t(30))).on_hover_text(tip(13)).clicked() {
                        open_dir_or_warn(&base);
                    }
                    let tdu2_packed = is_tdu2 && e.build == BUILD_PACKED && e.original_name.is_some();
                    if tdu2_packed {
                        if ui.button(format!("⟳ {}", t(33))).on_hover_text(tip(14)).clicked() {
                            crate::db::update(|d| {
                                d.Usersettings.Gamedirectory = base.to_string_lossy().to_string();
                                d.Usersettings.ExePath = e.path.clone();
                            });
                            next = Some(View::GameUpdate);
                        }
                        if ui.button(format!("🔌 {}", t(31))).on_hover_text(tip(15)).clicked() {
                            if base.is_dir() {
                                let _ = std::fs::write(base.join("GamePC.cpr"), crate::constants::GAMEPC_CPR);
                                winutil::message_async(t(42), "Project Paradise 2 - Server Connection", Icon::Info);
                            } else {
                                winutil::message_async(t(43), "Project Paradise 2 - Server Connection", Icon::Error);
                            }
                        }
                        if ui.button(format!("🧩 {}", t(32))).on_hover_text(tip(16)).clicked() {
                            crate::db::update(|d| d.Usersettings.Gamedirectory = base.to_string_lossy().to_string());
                            next = Some(View::ModBrowser);
                        }
                    } else {
                        ui.label(RichText::new(t(414)).size(13.0).color(pal().muted));
                    }
                });
            });
        }

        // 5) Action bar
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if primary_button(ui, t(34), Vec2::new(160.0, 36.0)).on_hover_text(tip(17)).clicked() && save_profile(e) {
                next = Some(View::Profiles);
            }
            if ui.add(egui::Button::new(t(9)).min_size(Vec2::new(0.0, 36.0))).on_hover_text(t(415)).clicked() {
                next = Some(View::Profiles);
            }
        });
        if let Some(v) = next {
            self.go(v);
        }
    }

    fn service(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(4));
        let pending = lock(&crate::cloud::CLOUD).pending.clone();
        if let Some(since) = pending {
            egui::Frame::none()
                .fill(pal().orange.linear_multiply(0.18))
                .stroke(Stroke::new(1.5_f32, pal().orange))
                .rounding(8.0)
                .inner_margin(Margin::symmetric(12.0, 8.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("⚠ {}", t(378))).strong().color(pal().orange));
                    ui.add(egui::Label::new(fmt(&t(377), &[&since])).wrap());
                });
            ui.add_space(8.0);
        }
        let (logged_in, busy, info, compare, progress, last_auto) = {
            let c = lock(&crate::cloud::CLOUD);
            (c.logged_in, c.busy, c.info.clone(), c.compare.clone(), c.progress.clone(), c.last_auto.clone())
        };
        card(ui, |ui| {
            ui.label(RichText::new(t(64)).size(18.0).strong().color(pal().accent));
            if !logged_in {
                egui::Grid::new("login").num_columns(2).spacing([20.0, 10.0]).show(ui, |ui| {
                    ui.label(t(65));
                    ui.add(egui::TextEdit::singleline(&mut self.cloud_user).desired_width(300.0));
                    ui.end_row();
                    ui.label(t(66));
                    ui.add(egui::TextEdit::singleline(&mut self.cloud_pass).password(true).desired_width(300.0));
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new(t(67))).on_hover_text(tip(18)).clicked() {
                        crate::cloud::login(self.cloud_user.trim().to_string(), self.cloud_pass.clone());
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            } else {
                if let Some(info) = &info {
                    // "Last check" is shown relative ("2 minuty temu") and ticks every second.
                    let ago = crate::lang::ago(info.checked.elapsed().as_secs());
                    // "Last check": wall-clock time of the check plus how long ago it was.
                    let checked = format!("{} ({ago})", info.checked_at);
                    let text = if info.exists {
                        fmt(&t(52), &[&t(53), &crate::net::format_file_size(info.size), &info.last_upload, &info.name, &checked])
                    } else {
                        format!("{}
{checked}", t(54))
                    };
                    ui.label(RichText::new(text).size(15.0));
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                }
                save_comparison(ui, &compare);
                ui.horizontal(|ui| {
                    if ui.button(t(68)).on_hover_text(tip(19)).clicked() {
                        crate::cloud::logout();
                        self.cloud_user.clear();
                        self.cloud_pass.clear();
                    }
                    if ui.button(t(69)).on_hover_text(tip(20)).clicked() {
                        crate::cloud::refresh_info();
                    }
                    // The button that brings both sides to the newest save "breathes" in the
                    // colour of the comparison banner.
                    let local_newer = matches!(compare, crate::cloud::Compare::LocalNewer { .. });
                    let cloud_newer = matches!(compare, crate::cloud::Compare::CloudNewer { .. } | crate::cloud::Compare::NoLocal);
                    if breathing_button(ui, t(70), pal().accent, local_newer && !busy, !busy).on_hover_text(tip(27)).clicked() {
                        crate::cloud::upload();
                    }
                    if breathing_button(ui, t(71), pal().orange, cloud_newer && !busy, !busy).on_hover_text(tip(26)).clicked() {
                        crate::cloud::download();
                    }
                });
                if !progress.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(progress);
                    });
                }
            }
            ui.add_space(6.0);
            let mut auto = *self.auto_sync.get_or_insert_with(crate::cloud::auto_sync_enabled);
            if check_box(ui, &mut auto, t(165)).on_hover_text(t(397)).changed() {
                crate::cloud::set_auto_sync(auto);
                self.auto_sync = Some(auto);
            }
            if !last_auto.is_empty() {
                ui.label(RichText::new(fmt(&t(168), &[&last_auto])).size(13.0).color(pal().muted));
            }
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            let mut s = crate::db::get(|d| d.Usersettings.clone());
            if check_box(ui, &mut s.LocalBackup, t(225)).on_hover_text(tip(21)).changed() {
                crate::db::update(|d| d.Usersettings.LocalBackup = s.LocalBackup);
                if s.LocalBackup {
                    let _ = std::fs::create_dir_all(backups_dir());
                }
            }
            if s.LocalBackup {
                ui.horizontal(|ui| {
                    let names = [t(226), t(227)];
                    let mut bt = s.BackupType.min(1) as usize;
                    let before = bt;
                    select_box(ui, "bt", 200.0, 200.0, names[bt].clone(), |ui| {
                        ui.selectable_value(&mut bt, 0, names[0].clone());
                        ui.selectable_value(&mut bt, 1, names[1].clone());
                    })
                    .on_hover_text(tip(23));
                    if bt != before {
                        crate::db::update(|d| d.Usersettings.BackupType = bt as u8);
                    }
                    ui.label(t(74));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.max_saves).desired_width(50.0)).on_hover_text(tip(24));
                    if r.changed() {
                        if let Ok(n) = self.max_saves.trim().parse::<i32>() {
                            crate::db::update(|d| d.Usersettings.NumOfBackups = n.max(1));
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.button(t(73)).on_hover_text(tip(25)).clicked() {
                    open_dir_or_warn(&SAVE_FOLDER);
                }
                // Always available: it also holds the archives made before cloud downloads.
                if ui.button(t(72)).on_hover_text(tip(22)).clicked() {
                    let _ = std::fs::create_dir_all(backups_dir());
                    open_dir_or_warn(&backups_dir());
                }
            });
        });
        ui.add_space(10.0);
        self.backups_card(ui);
    }

    /// `Local_Backups` list with one-click restore (re-read every 3 s).
    fn backups_card(&mut self, ui: &mut egui::Ui) {
        if self.backups.as_ref().map_or(true, |(t, _)| t.elapsed() > std::time::Duration::from_secs(3)) {
            self.backups = Some((std::time::Instant::now(), crate::backup::list_backups()));
        }
        let list = self.backups.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
        let busy = lock(&crate::cloud::CLOUD).busy || state::status().game_running;
        let mut restore = None;
        let mut delete = None;
        // A pending delete confirmation expires after 5 s.
        if self.confirm_delete.as_ref().is_some_and(|(_, at)| at.elapsed() > std::time::Duration::from_secs(5)) {
            self.confirm_delete = None;
        }
        let confirming = self.confirm_delete.as_ref().map(|(p, _)| p.clone());
        let mut create = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t(171)).size(18.0).strong().color(pal().accent));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let running = self.creating_backup.load(std::sync::atomic::Ordering::Relaxed);
                    if running {
                        ui.spinner();
                    }
                    if ui.add_enabled(!busy && !running, egui::Button::new(format!("💾 {}", t(317)))).on_hover_text(t(328)).clicked() {
                        create = true;
                    }
                });
            });
            if list.is_empty() {
                ui.label(RichText::new(t(176)).color(pal().muted));
                return;
            }
            // Legend: one chip per kind present in the list.
            ui.horizontal_wrapped(|ui| {
                for k in [BackupKind::Auto, BackupKind::Manual, BackupKind::BeforeRestore, BackupKind::BeforeCloud] {
                    if list.iter().any(|b| b.kind == k) {
                        let (name, color, hint) = backup_kind_style(k);
                        chip(ui, &name, color).on_hover_text(hint);
                    }
                }
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("backups").max_height(230.0).show(ui, |ui| {
                egui::Grid::new("backups_grid").num_columns(5).spacing([18.0, 6.0]).striped(true).show(ui, |ui| {
                    for b in &list {
                        let (kind_name, color, hint) = backup_kind_style(b.kind);
                        ui.horizontal(|ui| {
                            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter().circle_filled(dot.center(), 4.5, color);
                            ui.label(RichText::new(&b.name).monospace().size(13.0).color(color));
                        })
                        .response
                        .on_hover_text(format!("{kind_name}: {hint}"));
                        ui.label(RichText::new(&b.modified).size(13.0));
                        ui.label(RichText::new(crate::net::format_bytes(b.size as i64)).size(13.0).color(pal().muted));
                        if ui.add_enabled(!busy, egui::Button::new(t(172))).on_hover_text(t(329)).clicked() {
                            restore = Some(b.clone());
                        }
                        // Trash icon; the first click turns it into a red "confirm delete" button.
                        if confirming.as_ref() == Some(&b.path) {
                            let confirm = egui::Button::new(RichText::new(format!("🗑 {}", t(191))).strong().color(Color32::WHITE)).fill(pal().red);
                            if ui.add_enabled(!busy, confirm).clicked() {
                                delete = Some(b.clone());
                            }
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                        } else if ui.add_enabled(!busy, egui::Button::new(RichText::new("🗑").color(pal().red))).on_hover_text(t(191)).clicked() {
                            self.confirm_delete = Some((b.path.clone(), std::time::Instant::now()));
                        }
                        ui.end_row();
                    }
                });
            });
        });
        if create {
            let flag = self.creating_backup.clone();
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            std::thread::spawn(move || {
                match crate::backup::create_manual() {
                    Ok(Some(p)) => state::toast(fmt(&t(318), &[&p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()]), true),
                    Ok(None) => state::toast(t(319), false),
                    Err(e) => winutil::message_async(format!("Error: {e}"), "Project Paradise 2", Icon::Error),
                }
                flag.store(false, std::sync::atomic::Ordering::Relaxed);
                state::repaint();
            });
            self.backups = None;
        }
        if let Some(b) = delete {
            self.confirm_delete = None;
            match std::fs::remove_file(&b.path) {
                Ok(()) => {
                    crate::info!("Backup deleted: {}", b.path.display());
                    state::toast(fmt(&t(192), &[&b.name]), true);
                }
                Err(e) => winutil::message_async(format!("Error: {e}"), "Project Paradise 2", Icon::Error),
            }
            self.backups = None;
        }
        if let Some(b) = restore {
            if winutil::ask(&fmt(&t(173), &[&b.name, &"SaveBeforeRestore_<…>.zip"]), "Project Paradise 2") {
                std::thread::spawn(move || {
                    lock(&crate::cloud::CLOUD).busy = true;
                    let res = crate::backup::restore(&b.path);
                    lock(&crate::cloud::CLOUD).busy = false;
                    match res {
                        Ok(_) => {
                            state::toast(fmt(&t(174), &[&b.name]), true);
                            crate::cloud::refresh_info();
                        }
                        Err(e) => winutil::message_async(format!("Error: {e}"), "Project Paradise 2", Icon::Error),
                    }
                    state::repaint();
                });
                self.backups = None;
            }
        }
    }

    fn info(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t(5)).size(24.0).strong().color(pal().text));
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Launcher {LAUNCHER_VERSION} (Rust) · {}", fmt(&t(338), &[&crate::constants::BUILD_DATE]))).size(13.0).color(pal().muted));
        });
        ui.add_space(6.0);
        let hw = lock(&crate::hwinfo::INFO).clone();
        let two = ui.available_width() >= 820.0;
        let left = |this: &mut Self, ui: &mut egui::Ui| {
            this.info_system(ui, hw.as_ref());
            ui.add_space(12.0);
            this.info_requirements(ui, hw.as_ref());
        };
        let right = |this: &mut Self, ui: &mut egui::Ui, ctx: &egui::Context| {
            this.info_network(ui);
            ui.add_space(12.0);
            this.info_launcher(ui, ctx);
        };
        if two {
            ui.columns(2, |cols| {
                let (a, b) = cols.split_at_mut(1);
                left(self, &mut a[0]);
                right(self, &mut b[0], ctx);
            });
        } else {
            left(self, ui);
            ui.add_space(12.0);
            right(self, ui, ctx);
        }
        ui.add_space(12.0);
        for (mark, id) in [("¹", 362), ("²", 363), ("³", 364)] {
            ui.add(egui::Label::new(RichText::new(format!("{mark} {}", t(id))).size(12.5).color(pal().orange)).wrap());
        }
        // The network test result arrives in the background.
        if !lock(&crate::nat::RESULT).done || hw.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    fn info_system(&mut self, ui: &mut egui::Ui, hw: Option<&crate::hwinfo::HwInfo>) {
        info_card(ui, "🖥", &t(288), None, |ui| {
            let Some(hw) = hw else {
                ui.spinner();
                return;
            };
            info_row(ui, "💻", "OS", &hw.os, None);
            let cpu_detail = if hw.cpu_cores.is_empty() {
                String::new()
            } else {
                format!("{} · {} MHz", fmt(&t(302), &[&hw.cpu_cores, &hw.cpu_threads]), hw.cpu_mhz)
            };
            info_row(ui, "⚙", "CPU", &hw.cpu_name, Some(&cpu_detail));
            let ram_detail = (hw.ram_count > 0).then(|| format!("{} × RAM", hw.ram_count));
            info_row(ui, "💾", "RAM", &hw.ram_total, ram_detail.as_deref());
            for (k, (name, vram, driver)) in hw.gpus.iter().enumerate() {
                let detail = format!("{vram} · Driver {driver}");
                info_row(ui, if k == 0 { "🎮" } else { "" }, if k == 0 { "GPU" } else { "" }, name, Some(&detail));
            }
            let monitors = hw.monitors.join(", ");
            info_row(ui, "📺", &t(307), &hw.display_count.to_string(), (!monitors.is_empty()).then_some(monitors.as_str()));
        });
    }

    fn info_network(&mut self, ui: &mut egui::Ui) {
        use crate::nat::{Forwarding, NatStatus};
        let r = lock(&crate::nat::RESULT).clone();
        let badge = if r.done {
            let (text, color) = match r.after_upnp.shown_status() {
                NatStatus::Open => (t(303), pal().green),
                NatStatus::Moderate => (t(304), pal().orange),
                NatStatus::Strict => (t(305), pal().red),
                NatStatus::Blocked => (t(306), pal().red),
                NatStatus::Cgnat => ("CGNAT".to_string(), pal().orange),
                NatStatus::DsLite => ("DS-Lite".to_string(), pal().orange),
                NatStatus::Unknown => ("?".to_string(), pal().muted),
            };
            Some((format!("{text} ³"), color))
        } else {
            None
        };
        info_card(ui, "🌐", &t(289), badge, |ui| {
            if !r.done {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(t(204)).color(pal().muted));
                });
                return;
            }
            let reach = |ok: bool| if ok { (format!("✔ {}", t(294)), pal().green) } else { (format!("✖ {}", t(295)), pal().red) };
            let (text, color) = reach(r.after_upnp.external_reachable);
            info_row_colored(ui, "🖧", &t(292), &text, color);
            let (text, color) = reach(r.after_upnp.internal_reachable);
            info_row_colored(ui, "👥", &t(293), &text, color);
            let fwd = match r.forwarding {
                Forwarding::Upnp => format!("UPnP · Port {}", r.upnp_port),
                Forwarding::Natpmp => format!("NAT-PMP · Port {}", r.upnp_port),
                Forwarding::None => t(297),
            };
            info_row(ui, "🔌", &t(296), &fwd, None);
            // Only the first half of the public address unless the user reveals it: the page
            // often ends up in screenshots.
            let show = self.show_ip;
            let addr = match r.after_upnp.public_ip {
                Some(ip) if show => ip.to_string(),
                Some(std::net::IpAddr::V4(ip)) => {
                    let o = ip.octets();
                    format!("{}.{}.xxx.xxx", o[0], o[1])
                }
                Some(ip) => ip.to_string().split(':').take(2).collect::<Vec<_>>().join(":") + ":…",
                None => "–".into(),
            };
            let mut toggle = false;
            info_row_ext(ui, "📍", &t(309), RichText::new(&addr).color(pal().text), None, |ui| {
                if r.after_upnp.public_ip.is_none() {
                    return;
                }
                ui.add_space(8.0);
                let eye = egui::Button::new(RichText::new("👁").size(15.0).color(if show { pal().accent } else { pal().muted })).frame(false);
                if ui.add(eye).on_hover_text(t(if show { 311 } else { 310 })).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    toggle = true;
                }
            });
            if toggle {
                self.show_ip = !self.show_ip;
            }
        });
    }

    fn info_requirements(&mut self, ui: &mut egui::Ui, hw: Option<&crate::hwinfo::HwInfo>) {
        info_card(ui, "📦", &t(290), None, |ui| {
            let Some(hw) = hw else {
                ui.spinner();
                return;
            };
            ui.label(RichText::new("DirectX ¹").size(12.5).color(pal().muted));
            ui.horizontal_wrapped(|ui| {
                let ok = hw.directx9;
                chip(ui, &format!("{} 9.0c", if ok { "✔" } else { "✖" }), if ok { pal().green } else { pal().red })
                    .on_hover_text(fmt(&t(360), &[&crate::hwinfo::D3DX9_FILE]));
            });
            ui.add_space(4.0);
            for x64 in [false, true] {
                let mark = if x64 { "" } else { " ²" };
                ui.label(RichText::new(format!("Visual C++ ({}){mark}", if x64 { "x64" } else { "x86" })).size(12.5).color(pal().muted));
                ui.horizontal_wrapped(|ui| {
                    for (year, _, ok) in hw.vc_list.iter().filter(|(_, a, _)| *a == x64) {
                        chip(ui, &format!("{} {year}", if *ok { "✔" } else { "✖" }), if *ok { pal().green } else { pal().red });
                    }
                });
                ui.add_space(4.0);
            }
            // TDU2 needs the 32-bit 2005 and 2008 runtimes.
            let needed_ok = hw.vc_list.iter().filter(|(y, x64, _)| !x64 && (*y == "2005" || *y == "2008")).all(|(_, _, ok)| *ok);
            ui.add_space(2.0);
            if needed_ok && hw.directx9 {
                ui.label(RichText::new(format!("✔ {}", t(298))).color(pal().green));
            }
            if !hw.directx9 {
                ui.add(egui::Label::new(RichText::new(format!("⚠ {} ¹", t(361))).color(pal().orange)).wrap());
                ui.horizontal(|ui| {
                    if ui.button(format!("⬇ {}", t(365))).on_hover_text(DX_WEB_INSTALLER).clicked() {
                        winutil::shell_open(DX_WEB_INSTALLER);
                    }
                });
            }
            if !needed_ok {
                ui.add(egui::Label::new(RichText::new(format!("⚠ {} ²", t(299))).color(pal().orange)).wrap());
                ui.horizontal(|ui| {
                    if ui.button(format!("⬇ {}", t(416))).on_hover_text(VC_ALL_IN_ONE).clicked() {
                        winutil::shell_open(VC_ALL_IN_ONE);
                    }
                });
            }
        });
    }

    fn info_launcher(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let badge = match lock(&crate::selfupdate::STATE).check {
            crate::selfupdate::Check::UpToDate => Some((t(300), pal().green)),
            crate::selfupdate::Check::Available(_) => Some((t(301), pal().accent)),
            _ => None,
        };
        let update_available = matches!(badge.as_ref(), Some((_, c)) if *c == pal().accent);
        info_card(ui, "🚀", &t(291), badge, |ui| {
            info_row(ui, "🏷", &t(308), &format!("{LAUNCHER_VERSION} (Rust)"), None);
            info_row(ui, "📅", &t(359), crate::constants::BUILD_DATE, None);
            let logs = DOCUMENTS_FOLDER.join("Log");
            // Shown relative to "Documents" (shorter, and no user name in screenshots).
            let shown = dirs::document_dir()
                .and_then(|d| logs.strip_prefix(&d).ok().map(|r| std::path::Path::new("Documents").join(r)))
                .unwrap_or_else(|| logs.clone());
            info_row(ui, "📁", "Logs", &shown.display().to_string(), None);
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if update_available && ui.button(format!("⟳ {}", t(301))).clicked() {
                    self.go(View::LauncherUpdate);
                }
                if ui.button(format!("📋 {}", t(211))).on_hover_text(t(386)).clicked() {
                    ctx.output_mut(|o| o.copied_text = crate::hwinfo::clipboard_report());
                    winutil::message_async(t(212), "Project Paradise 2 - Infocreator", Icon::Info);
                }
                if ui.button(format!("📝 {}", t(180))).on_hover_text(t(387)).clicked() {
                    let (text, lines) = crate::logger::report_text();
                    ctx.output_mut(|o| o.copied_text = text);
                    winutil::message_async(fmt(&t(181), &[&lines]), "Project Paradise 2 - Infocreator", Icon::Info);
                }
                if ui.button(format!("📂 {}", t(206))).on_hover_text(t(207)).clicked() {
                    open_dir_or_warn(&logs);
                }
            });
        });
    }

    fn about(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(6));
        let r = ui.add(egui::Label::new(RichText::new(t(138)).size(16.0)).sense(Sense::click()));
        if r.clicked() {
            self.about_clicks += 1;
            if self.about_clicks == 7 {
                winutil::message_async(t(234), "Easter Egg Found!", Icon::Info);
                winutil::shell_open("https://cdn.project-paradise2.de/Requests/easteregg.html");
            }
        }
        ui.add_space(6.0);
        let icons = self
            .social
            .get_or_insert_with(|| {
                const PNGS: [(&str, &[u8]); 4] = [
                    ("github", include_bytes!("../assets/social/github.png")),
                    ("facebook", include_bytes!("../assets/social/facebook.png")),
                    ("youtube", include_bytes!("../assets/social/youtube.png")),
                    ("x", include_bytes!("../assets/social/x.png")),
                ];
                PNGS.iter()
                    .map(|(n, b)| {
                        let img = state::decode_image(b, 64).unwrap_or_else(|| egui::ColorImage::new([1, 1], Color32::TRANSPARENT));
                        ui.ctx().load_texture(format!("social_{n}"), img, egui::TextureOptions::LINEAR)
                    })
                    .collect()
            })
            .clone();
        ui.horizontal_wrapped(|ui| {
            // (icon texture index or emoji, label, url)
            let links: [(Result<usize, &str>, &str, &str); 6] = [
                (Ok(0), "GitHub", "https://github.com/Project-Paradise-2"),
                (Err("🌐"), "Website", "https://project-paradise2.de/"),
                (Ok(1), "Facebook", "https://www.facebook.com/tdupp2"),
                (Ok(2), "YouTube", "https://www.youtube.com/@ProjectParadise2"),
                (Ok(3), "X", "https://x.com/ProjParadise2"),
                (Err("🐞"), "Bug Tracker", "https://bug.project-paradise2.de/"),
            ];
            for (icon, label, url) in links {
                let button = match icon {
                    Ok(i) => egui::Button::image_and_text(
                        egui::Image::from_texture(egui::load::SizedTexture::from_handle(&icons[i])).fit_to_exact_size(Vec2::splat(18.0)).tint(pal().text),
                        label,
                    ),
                    Err(emoji) => egui::Button::new(format!("{emoji} {label}")),
                };
                if ui.add(button).on_hover_text(fmt(&t(357), &[&url])).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    winutil::shell_open(url);
                }
            }
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            card(&mut cols[0], |ui| {
                ui.label(RichText::new(crate::lang::about()).size(14.0));
            });
            card(&mut cols[1], |ui| match &*lock(&crate::startup::ABOUT) {
                Fetch::Loading => {
                    ui.spinner();
                }
                Fetch::Failed => {
                    ui.label(RichText::new(t(213)).color(pal().muted));
                }
                Fetch::Ready(s) => {
                    for (title, list) in [(t(214), &s.Team), (t(215), &s.Patreons), (t(216), &s.Booster)] {
                        ui.label(RichText::new(title).strong().color(pal().accent));
                        for n in list {
                            ui.label(format!("• {n}"));
                        }
                        ui.add_space(6.0);
                    }
                }
            });
        });
    }

    fn game_update(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(33));
        let (lines, status, status_visible, total, total_text, dl, dl_text, running, flagged) = {
            let u = lock(&UPDATE_UI);
            (
                u.lines.clone(),
                u.status.clone(),
                u.status_visible,
                u.total,
                u.total_text.clone(),
                u.dl,
                u.dl_text.clone(),
                u.running,
                u.flagged.clone(),
            )
        };
        let gamedir = crate::db::get(|d| d.Usersettings.Gamedirectory.clone());
        ui.label(RichText::new(&gamedir).size(12.0).color(pal().muted));
        if status_visible && !status.is_empty() {
            ui.label(RichText::new(status).size(16.0).color(pal().accent));
        }
        // Fixed width so the bars do not resize with their text.
        let w = ui.available_width();
        ui.add(egui::ProgressBar::new(total).text(total_text).desired_width(w));
        if dl > 0.0 || !dl_text.is_empty() {
            ui.add(egui::ProgressBar::new(dl).text(dl_text).desired_width(w));
        }
        ui.add_space(6.0);
        egui::Frame::none().fill(pal().console).rounding(8.0).inner_margin(Margin::same(10.0)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("console").max_height(300.0).auto_shrink([false, false]).stick_to_bottom(true).show_rows(
                ui,
                18.0,
                lines.len(),
                |ui, range| {
                    for (msg, kind) in &lines[range] {
                        let c = match kind {
                            0 => pal().orange,
                            1 => pal().green,
                            2 => pal().red,
                            3 => Color32::from_rgb(0, 100, 0),
                            4 => Color32::from_rgb(139, 0, 0),
                            6 => Color32::from_rgb(0x8A, 0xB4, 0xF8),
                            _ => pal().wheat,
                        };
                        ui.label(RichText::new(msg).monospace().size(13.0).color(c));
                    }
                },
            );
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!running, egui::Button::new(t(9))).clicked() {
                self.go(View::ProfileEdit);
            }
            if ui.add_enabled(!running, egui::Button::new(t(159))).on_hover_text(t(388)).clicked() {
                update::start(false);
            }
            if !running && primary_button(ui, t(153), Vec2::new(240.0, 32.0)).on_hover_text(t(389)).clicked() {
                update::start(true);
            }
            if running {
                ui.spinner();
            }
        });
        ui.add_space(10.0);

        // Exclusions
        let patterns = crate::exclusions::list(&gamedir);
        card(ui, |ui| {
            ui.label(RichText::new(t(148)).size(18.0).strong().color(pal().accent));
            ui.label(RichText::new(t(149)).size(13.0).color(pal().muted));
            ui.add_space(4.0);
            if patterns.is_empty() {
                ui.label(RichText::new(t(162)).color(pal().muted));
            }
            for p in &patterns {
                ui.horizontal(|ui| {
                    if ui.add_enabled(!running, egui::Button::new(RichText::new("🗑").color(pal().red))).clicked() {
                        crate::exclusions::remove(&gamedir, p);
                    }
                    ui.label(RichText::new(p).monospace());
                });
            }
            ui.add_space(4.0);
            ui.add_enabled_ui(!running && !gamedir.is_empty(), |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut self.excl_input).hint_text(RichText::new("GamePC.cpr, Euro/Bnk/*.bnk").color(Color32::from_rgb(0x6A, 0x70, 0x80)).italics()).desired_width(360.0));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button(t(150)).clicked() || enter) && crate::exclusions::add(&gamedir, &self.excl_input) {
                        self.excl_input.clear();
                    }
                    if ui.button(t(151)).clicked() {
                        if let Some(f) = rfd::FileDialog::new().set_directory(&gamedir).pick_file() {
                            match crate::exclusions::relative_to(&gamedir, &f) {
                                Some(rel) => {
                                    crate::exclusions::add(&gamedir, &rel);
                                }
                                None => winutil::message_async(fmt(&t(229), &[&gamedir]), "Project Paradise 2", Icon::Warning),
                            }
                        }
                    }
                });
            });
            let offer: Vec<&String> = flagged.iter().filter(|f| !crate::exclusions::is_excluded(&patterns, f)).collect();
            if !offer.is_empty() && !running {
                ui.add_space(6.0);
                ui.label(RichText::new(t(158)).strong());
                for f in offer {
                    ui.horizontal(|ui| {
                        if ui.button(t(154)).on_hover_text(t(390)).clicked() {
                            crate::exclusions::add(&gamedir, f);
                        }
                        ui.label(RichText::new(f).monospace().color(pal().orange));
                    });
                }
            }
        });
    }

    fn launcher_update(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(217));
        let (check, progress, error) = {
            let s = lock(&crate::selfupdate::STATE);
            (s.check.clone(), s.progress, s.error.clone())
        };
        let release = match check {
            crate::selfupdate::Check::Available(r) => r,
            crate::selfupdate::Check::Checking => {
                ui.spinner();
                return;
            }
            crate::selfupdate::Check::Failed(e) => {
                ui.label(RichText::new(fmt(&t(251), &[&e])).color(pal().red));
                if ui.button(t(9)).clicked() {
                    self.go(View::Home);
                }
                return;
            }
            _ => {
                ui.label(fmt(&t(250), &[&LAUNCHER_VERSION]));
                if ui.button(t(9)).clicked() {
                    self.go(View::Home);
                }
                return;
            }
        };
        ui.label(RichText::new(fmt(&t(255), &[&release.version()])).size(18.0).strong().color(pal().accent));
        ui.label(fmt(&t(221), &[&LAUNCHER_VERSION, &release.version()]));
        card(ui, |ui| {
            ui.label(RichText::new(t(235)).strong());
            if let Some(name) = release.name.as_deref().filter(|n| !n.trim().is_empty()) {
                ui.label(RichText::new(name).color(pal().accent));
            }
            let notes_h = (ui.ctx().screen_rect().height() - 360.0).max(220.0);
            egui::ScrollArea::vertical().id_salt("release_notes").max_height(notes_h).show(ui, |ui| {
                crate::markdown::show(ui, release.body.as_deref().unwrap_or_default());
            });
        });
        ui.add_space(8.0);
        if let Some(e) = &error {
            ui.label(RichText::new(fmt(&t(259), &[e])).color(pal().red));
        }
        if let Some(pr) = progress {
            ui.label(t(258));
            ui.add(egui::ProgressBar::new(pr).show_percentage());
        }
        let has_exe = release.exe_asset().is_some();
        if !has_exe {
            ui.label(RichText::new(t(252)).color(pal().orange));
        }
        ui.horizontal_wrapped(|ui| {
            let busy = progress.is_some() || state::status().game_running;
            if has_exe && ui.add_enabled(!busy, egui::Button::new(RichText::new(t(256)).size(17.0).strong().color(pal().on_accent)).fill(pal().accent).min_size(Vec2::new(220.0, 36.0))).on_hover_text(t(391)).clicked() {
                crate::selfupdate::install(release.clone());
            }
            if ui.button(t(257)).clicked() {
                winutil::shell_open(&release.html_url);
            }
            if ui.add_enabled(progress.is_none(), egui::Button::new(t(219))).on_hover_text(t(392)).clicked() {
                self.go(View::Home);
            }
        });
    }

    fn mod_texture(&mut self, ctx: &egui::Context, gen: u64, idx: usize, entry: &ModEntry) -> Option<TextureHandle> {
        let id = entry as *const ModEntry as usize;
        if let Some((e, t)) = self.mod_tex.get(&(gen, idx)) {
            if *e == id {
                return Some(t.clone());
            }
        }
        // The texture keeps the pixels on the GPU; the CPU copy is no longer needed.
        let img = lock(&entry.image).take()?;
        let tex = ctx.load_texture(format!("mod-{gen}-{idx}"), img, egui::TextureOptions::LINEAR);
        self.mod_tex.retain(|(g, _), _| *g == gen);
        self.mod_tex.insert((gen, idx), (id, tex.clone()));
        Some(tex)
    }

    fn mod_browser(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        heading(ui, t(32));
        let (entries, status, gen, loading) = {
            let b = lock(&BROWSER);
            (b.entries.clone(), b.status.clone(), b.generation, b.loading)
        };
        let profile = state::current_profile();
        let problems = if loading { Vec::new() } else { mods::file_problems() };
        ui.horizontal(|ui| {
            if ui.button(t(9)).clicked() {
                self.go(View::ProfileEdit);
            }
            if breathing_button(ui, t(131), pal().orange, !problems.is_empty(), true).on_hover_text(t(385)).clicked() {
                self.installed_page = 0;
                self.go(View::InstalledMods);
            }
            ui.label(RichText::new(status).color(pal().muted));
            if loading {
                ui.spinner();
            } else if ui.button("⟳").on_hover_text(t(8)).clicked() {
                mods::load_all();
            }
            if !problems.is_empty() {
                ui.label(RichText::new(format!("⚠ {}", fmt(&t(315), &[&problems.len()]))).color(pal().orange)).on_hover_text(problems.join("\n"));
            }
        });
        ui.add_space(6.0);
        self.mod_queue_panel(ui);
        ui.add_space(6.0);
        let card_w = 176.0;
        let mut open = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            for (i, e) in entries.iter().enumerate() {
                // Placeholder only while loading; a mod that failed to load is left out.
                if e.is_none() && !loading {
                    continue;
                }
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, 210.0), Sense::click());
                let painter = ui.painter_at(rect);
                let hovered = resp.hovered();
                painter.rect(rect, 10.0, if hovered { pal().hover } else { pal().panel }, Stroke::NONE);
                match e {
                    None => {
                        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "…", FontId::proportional(24.0), pal().muted);
                    }
                    Some(entry) => {
                        let img_rect = egui::Rect::from_min_size(rect.min + Vec2::new(8.0, 8.0), Vec2::new(card_w - 16.0, card_w - 16.0));
                        if let Some(tex) = self.mod_texture(ctx, gen, i, entry) {
                            egui::Image::from_texture(egui::load::SizedTexture::from_handle(&tex)).rounding(8.0).paint_at(ui, img_rect);
                        }
                        let name = &entry.data.Modname;
                        let color = match &profile {
                            Some(p) if p.is_mod_installed(name) => {
                                if p.installed_version_matches(name, &entry.data.Modversion) {
                                    pal().olive
                                } else {
                                    pal().orange
                                }
                            }
                            _ => pal().wheat,
                        };
                        let galley = ui.painter().layout(name.clone(), FontId::proportional(13.0), color, card_w - 16.0);
                        painter.galley(egui::pos2(rect.left() + 8.0, img_rect.bottom() + 6.0), galley, color);
                        // Queue checkbox in the image corner (on top of the card, so it wins the click).
                        let mut selected = mods::queued(name);
                        if selected {
                            painter.rect_stroke(rect, 10.0, Stroke::new(2.0_f32, pal().accent));
                        }
                        // Drawn by hand: `ui.put` would move the layout cursor and stagger the cards.
                        let cb = egui::Rect::from_min_size(egui::pos2(img_rect.right() - 30.0, img_rect.top() + 6.0), Vec2::splat(24.0));
                        let r = ui.interact(cb, ui.id().with(("queue", gen, i)), Sense::click()).on_hover_text(t(196));
                        let fill = if selected { pal().accent } else if r.hovered() { Color32::from_black_alpha(220) } else { Color32::from_black_alpha(170) };
                        painter.rect(cb, 6.0, fill, Stroke::new(1.5_f32, if selected { pal().accent } else { pal().text }));
                        if selected {
                            painter.text(cb.center(), egui::Align2::CENTER_CENTER, "✔", FontId::proportional(16.0), pal().on_accent);
                        }
                        if r.clicked() {
                            selected = !selected;
                            mods::queue_toggle(entry);
                        } else if resp.clicked() && !r.hovered() {
                            open = Some(i);
                        }
                        let _ = selected;
                    }
                }
            }
        });
        ui.add_space(8.0);
        if let Some(i) = open {
            self.go(View::ModDetail(i));
        }
    }

    /// Selected mods + "Download all" / "Clear selection" (also shows the batch progress).
    fn mod_queue_panel(&mut self, ui: &mut egui::Ui) {
        let queue = lock(&mods::QUEUE).clone();
        let (inst_running, inst_title, inst_status, inst_progress) = {
            let i = lock(&INSTALL);
            (i.running, i.title.clone(), i.status.clone(), i.progress)
        };
        let busy = inst_running || lock(&mods::MOD_UPDATES).updating_all;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(fmt(&t(193), &[&queue.len()])).size(17.0).strong().color(pal().accent));
                if queue.is_empty() {
                    ui.label(RichText::new(t(198)).color(pal().muted));
                    return;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!busy, egui::Button::new(t(195))).on_hover_text(t(394)).clicked() {
                        mods::queue_clear();
                    }
                    if breathing_button(ui, t(194), pal().accent, !busy, !busy).on_hover_text(t(393)).clicked() {
                        if state::current_profile().is_none() {
                            winutil::message_async(t(140), "Project Paradise 2 - Mod Manager", Icon::Warning);
                        } else {
                            mods::install_queue();
                        }
                    }
                });
            });
            if !queue.is_empty() {
                // One mod per row in a fixed-height scrollable list (~4 rows): the panel never
                // grows, long names are truncated instead of widening the page.
                let width = ui.available_width();
                egui::ScrollArea::vertical().id_salt("mod_queue").max_height(112.0).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_max_width(width);
                    for (n, e) in queue.iter().enumerate() {
                        egui::Frame::none().fill(if n % 2 == 0 { pal().bg } else { pal().panel }).rounding(4.0).inner_margin(Margin::symmetric(8.0, 2.0)).show(ui, |ui| {
                            ui.set_width(width - 30.0);
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!busy, egui::Button::new(RichText::new("×").color(pal().red)).frame(false)).on_hover_text(t(197)).clicked() {
                                    mods::queue_toggle(e);
                                }
                                ui.label(RichText::new(&e.data.Modversion).size(12.0).color(pal().muted));
                                ui.add(egui::Label::new(RichText::new(&e.data.Modname).size(13.0)).truncate());
                            });
                        });
                    }
                });
                if queue.len() > 4 {
                    ui.label(RichText::new(format!("⬇ {}", fmt(&t(200), &[&(queue.len() - 4)]))).size(12.0).color(pal().muted));
                }
            }
            if busy {
                ui.label(RichText::new(inst_title).strong());
                ui.label(inst_status);
                ui.add(egui::ProgressBar::new(inst_progress).show_percentage());
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        });
    }

    fn mod_detail(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, idx: usize) {
        let (entry, gen) = {
            let b = lock(&BROWSER);
            (b.entries.get(idx).cloned().flatten(), b.generation)
        };
        let Some(entry) = entry else {
            self.go(View::ModBrowser);
            return;
        };
        let m = &entry.data;
        if ui.button(t(117)).clicked() {
            self.go(View::ModBrowser);
            return;
        }
        heading(ui, &m.Modname);
        ui.horizontal_top(|ui| {
            if let Some(tex) = self.mod_texture(ctx, gen, idx, &entry) {
                ui.add(egui::Image::from_texture(egui::load::SizedTexture::from_handle(&tex)).fit_to_exact_size(Vec2::splat(300.0)).rounding(10.0));
            }
            ui.vertical(|ui| {
                egui::Grid::new("md").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    let rows: [(usize, String); 8] = [
                        (118, m.ModCreator.clone()),
                        (127, m.Modname.clone()),
                        (120, m.Modversion.clone()),
                        (121, m.File.len().to_string()),
                        (122, crate::net::format_bytes(m.Downloadsize)),
                        (123, crate::net::format_bytes(m.Discsize)),
                        (124, format!("{}x", entry.info.Uploads)),
                        (125, format!("{}x", entry.info.Downloads)),
                    ];
                    for (k, v) in rows {
                        ui.label(RichText::new(t(k)).color(pal().accent));
                        ui.label(v);
                        ui.end_row();
                    }
                });
            });
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new(t(119)).color(pal().accent));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for word in m.Moddescription.split(' ') {
                    if word.contains("https") {
                        if ui.link(word.replace("https://", "")).clicked() {
                            winutil::shell_open(word.trim());
                        }
                    } else {
                        ui.label(word);
                    }
                }
            });
        });
        ui.add_space(8.0);
        let (running, finished, title, status, progress, inst_name) = {
            let i = lock(&INSTALL);
            (i.running, i.finished, i.title.clone(), i.status.clone(), i.progress, i.mod_name.clone())
        };
        ui.horizontal(|ui| {
            if primary_button(ui, t(126), Vec2::new(220.0, 40.0)).on_hover_text(t(395)).clicked() && !running {
                if state::current_profile().is_none() {
                    winutil::message_async(t(140), "Project Paradise 2 - Mod Manager", Icon::Warning);
                } else {
                    mods::install(entry.clone());
                }
            }
            let label = if mods::queued(&m.Modname) { format!("✔ {}", t(197)) } else { format!("+ {}", t(196)) };
            if ui.add_sized([200.0, 40.0], egui::Button::new(label)).on_hover_text(t(396)).clicked() {
                mods::queue_toggle(&entry);
            }
        });
        if (running || finished) && inst_name == m.Modname {
            card(ui, |ui| {
                ui.label(RichText::new(title).strong());
                ui.label(status);
                ui.add(egui::ProgressBar::new(progress).show_percentage());
            });
        }
    }

    fn installed_mods(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(131));
        let (checking, updating_all, results) = {
            let u = lock(&mods::MOD_UPDATES);
            (u.running, u.updating_all, u.results.clone())
        };
        let (inst_running, inst_title, inst_status, inst_progress) = {
            let i = lock(&INSTALL);
            (i.running, i.title.clone(), i.status.clone(), i.progress)
        };
        let busy = checking || updating_all || inst_running;
        let updates: Vec<Arc<ModEntry>> = results.values().filter_map(|s| s.entry().cloned()).collect();
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(t(9))).clicked() {
                self.go(View::ModBrowser);
            }
            if ui.add_enabled(!busy, egui::Button::new(t(69))).on_hover_text(t(380)).clicked() {
                mods::check_updates();
            }
            if !updates.is_empty() && breathing_button(ui, fmt(&t(185), &[&updates.len()]), pal().orange, !busy, !busy).on_hover_text(t(381)).clicked() {
                mods::update_all(updates.clone());
            }
            if checking {
                ui.spinner();
                ui.label(RichText::new(t(182)).color(pal().muted));
            } else if !busy && updates.is_empty() && !results.is_empty() {
                ui.label(RichText::new(format!("✔ {}", t(188))).color(pal().green));
            }
        });
        if inst_running || updating_all {
            card(ui, |ui| {
                ui.label(RichText::new(inst_title).strong());
                ui.label(inst_status);
                ui.add(egui::ProgressBar::new(inst_progress).show_percentage());
            });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        ui.add_space(6.0);
        let mods_list = state::current_profile().map(|p| p.Usermods).unwrap_or_default();
        const PER_PAGE: usize = 7;
        let pages = mods_list.len().div_ceil(PER_PAGE).max(1);
        self.installed_page = self.installed_page.min(pages - 1);
        let start = self.installed_page * PER_PAGE;
        let mut remove = None;
        let mut update_one = None;
        for (i, m) in mods_list.iter().enumerate().skip(start).take(PER_PAGE) {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&m.Name).strong());
                        ui.label(RichText::new(format!("[{}] {}", m.Version, fmt(&t(230), &[&m.Installed]))).size(13.0).color(pal().muted));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!busy, egui::Button::new(RichText::new("🗑").color(pal().red))).on_hover_text(t(384)).clicked() {
                            remove = Some(i);
                        }
                        match results.get(&m.Name) {
                            Some(mods::ModStatus::Update { remote, entry }) => {
                                if ui.add_enabled(!busy, egui::Button::new(t(189))).on_hover_text(t(383)).clicked() {
                                    update_one = Some(entry.clone());
                                }
                                ui.label(RichText::new(fmt(&t(183), &[&m.Version, remote])).color(pal().orange));
                            }
                            Some(mods::ModStatus::Hotfix { files, entry }) | Some(mods::ModStatus::Repair { files, entry }) => {
                                let hotfix = matches!(results.get(&m.Name), Some(mods::ModStatus::Hotfix { .. }));
                                if ui.add_enabled(!busy, egui::Button::new(t(if hotfix { 189 } else { 314 }))).on_hover_text(t(if hotfix { 383 } else { 382 })).clicked() {
                                    update_one = Some(entry.clone());
                                }
                                let (text, color) = if hotfix { (fmt(&t(312), &[&files.len()]), pal().orange) } else { (format!("⚠ {}", fmt(&t(313), &[&files.len()])), pal().red) };
                                let shown: Vec<&str> = files.iter().take(15).map(String::as_str).collect();
                                let mut tip = if hotfix { String::new() } else { format!("{}\n", t(316)) };
                                tip.push_str(&shown.join("\n"));
                                if files.len() > shown.len() {
                                    tip.push_str(&format!("\n… (+{})", files.len() - shown.len()));
                                }
                                ui.label(RichText::new(text).color(color)).on_hover_text(tip);
                            }
                            Some(mods::ModStatus::UpToDate) => {
                                ui.label(RichText::new(format!("✔ {}", t(184))).color(pal().green));
                            }
                            Some(mods::ModStatus::NotFound) => {
                                ui.label(RichText::new(t(186)).color(pal().muted));
                            }
                            None if checking => {
                                ui.spinner();
                            }
                            None => {}
                        }
                    });
                });
            });
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(self.installed_page > 0, egui::Button::new("◀")).clicked() {
                self.installed_page -= 1;
            }
            ui.label(format!(" - {} / {} - ", self.installed_page + 1, pages));
            if ui.add_enabled(self.installed_page + 1 < pages, egui::Button::new("▶")).clicked() {
                self.installed_page += 1;
            }
        });
        if let Some(e) = update_one {
            mods::update_all(vec![e]);
        }
        if let Some(i) = remove {
            match mods::uninstall(i) {
                Ok(msg) => winutil::message_async(msg, "Project Paradise 2 - Mod Manager", Icon::Info),
                Err(msg) => winutil::message_async(msg, "Project Paradise 2 - Mod Manager", Icon::Error),
            }
        }
    }
}

/// Centered dialog over a dimmed window (blocks clicks behind it).
fn modal(ctx: &egui::Context, id: &str, title: &str, color: Color32, body: impl FnOnce(&mut egui::Ui)) {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new((id, "dim"))).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        ui.allocate_rect(screen, Sense::click_and_drag());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(150));
    });
    egui::Area::new(egui::Id::new(id)).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        egui::Frame::none()
            .fill(pal().panel)
            .stroke(Stroke::new(1.5_f32, color))
            .rounding(12.0)
            .inner_margin(Margin::same(22.0))
            .show(ui, |ui| {
                ui.set_width((screen.width() - 120.0).clamp(320.0, 560.0));
                ui.label(RichText::new(title).size(22.0).strong().color(color));
                ui.add_space(6.0);
                body(ui);
            });
    });
}

/// Settings section: a card with an icon + title and a one-line description of what it holds.
fn section(ui: &mut egui::Ui, icon: &str, title: &str, desc: &str, add: impl FnOnce(&mut egui::Ui)) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon).size(18.0).color(pal().accent));
            ui.label(RichText::new(title).size(18.0).strong().color(pal().accent));
        });
        ui.label(RichText::new(desc).size(13.0).color(pal().muted));
        ui.add_space(6.0);
        add(ui);
    });
    ui.add_space(8.0);
}

/// Two-column grid of a settings section; the label column has the same width everywhere.
fn settings_grid(ui: &mut egui::Ui, id: &str, label_w: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).min_col_width(label_w).spacing([24.0, 12.0]).show(ui, add);
}

/// Drop-down list that stands out from buttons: accent-tinted field and outline, ▾ arrow
/// (egui's own), and a popup up to `height` tall.
fn select_box(ui: &mut egui::Ui, id: &str, width: f32, height: f32, selected: impl Into<egui::WidgetText>, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    ui.scope(|ui| {
        let c = pal();
        let w = &mut ui.visuals_mut().widgets;
        let fill = lerp_color(c.field, c.accent, 0.10);
        w.inactive.weak_bg_fill = fill;
        w.inactive.bg_fill = fill;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, lerp_color(c.border, c.accent, 0.6));
        w.hovered.weak_bg_fill = lerp_color(c.field, c.accent, 0.18);
        w.hovered.bg_stroke = Stroke::new(1.5_f32, c.accent);
        w.open.weak_bg_fill = lerp_color(c.field, c.accent, 0.18);
        w.open.bg_stroke = Stroke::new(1.5_f32, c.accent);
        egui::ComboBox::from_id_salt(id).width(width).height(height).selected_text(selected).show_ui(ui, add).response
    })
    .inner
}

/// Name, colour and explanation of a backup kind.
/// Microsoft's DirectX End-User Runtime web installer (dxwebsetup.exe, official download).
const DX_WEB_INSTALLER: &str = "https://download.microsoft.com/download/1/7/1/1718CCC4-6315-4D8E-9543-8E28A4E18C4C/dxwebsetup.exe";
/// All Visual C++ runtimes (2005 – 2022, x86 and x64) in one installer.
const VC_ALL_IN_ONE: &str = "https://www.techpowerup.com/download/visual-c-redistributable-runtime-package-all-in-one/";

fn backup_kind_style(k: BackupKind) -> (String, Color32, String) {
    match k {
        BackupKind::Auto => (t(320), pal().green, t(324)),
        // Fixed violet: never equal to any palette colour, so manual backups stay distinct with every accent.
        BackupKind::Manual => (
            t(321),
            if crate::theme::is_light() { Color32::from_rgb(124, 58, 237) } else { Color32::from_rgb(183, 148, 246) },
            t(325),
        ),
        BackupKind::BeforeRestore => (t(322), pal().wheat, t(326)),
        BackupKind::BeforeCloud => (t(323), pal().blue, t(327)),
        BackupKind::Other => ("–".into(), pal().muted, String::new()),
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Button whose fill and outline slowly pulse ("breathe") in `color` while `breathing`.
fn breathing_button(ui: &mut egui::Ui, text: String, color: Color32, breathing: bool, enabled: bool) -> egui::Response {
    if !breathing {
        return ui.add_enabled(enabled, egui::Button::new(text));
    }
    // 0..1..0 every 2.4 s, eased with a sine so it feels like breathing rather than blinking.
    let time = ui.input(|i| i.time) as f32;
    let phase = 0.5 - 0.5 * (time * std::f32::consts::TAU / 2.4).cos();
    let fill = lerp_color(pal().panel, color, 0.15 + 0.55 * phase);
    let stroke = lerp_color(pal().panel, color, 0.5 + 0.5 * phase);
    // Constant, strong text colour – a text colour that pulses with the fill lost contrast.
    let text_color = pal().text;
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    ui.add_enabled(enabled, egui::Button::new(RichText::new(text).strong().color(text_color)).fill(fill).stroke(Stroke::new(1.5_f32, stroke)))
}

/// Coloured banner telling which save (cloud or local) is newer, based on `PLAYERSAVE/DATA`.
fn save_comparison(ui: &mut egui::Ui, c: &crate::cloud::Compare) {
    use crate::cloud::Compare::*;
    let banner = |ui: &mut egui::Ui, color: Color32, icon: &str, text: String, detail: Option<String>| {
        egui::Frame::none()
            .fill(color.linear_multiply(0.18))
            .stroke(Stroke::new(1.5_f32, color))
            .rounding(8.0)
            .inner_margin(Margin::symmetric(12.0, 8.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("{icon}  {text}")).size(17.0).strong().color(color));
                if let Some(d) = detail {
                    ui.label(RichText::new(d).size(13.0).color(pal().text));
                }
            });
    };
    let times = |l: &str, c: &str| Some(fmt(&t(146), &[&l, &c]));
    match c {
        Unknown => {}
        Same { local, cloud } => banner(ui, pal().green, "✔", t(144), times(local, cloud)),
        CloudNewer { local, cloud } => banner(ui, pal().orange, "☁", t(142), times(local, cloud)),
        LocalNewer { local, cloud } => banner(ui, pal().accent, "💾", t(143), times(local, cloud)),
        NoLocal => banner(ui, pal().orange, "☁", t(145), None),
        Conflict { local, cloud } => banner(ui, pal().red, "⚠", t(163), times(local, cloud)),
        NoHistory { local, cloud } => banner(ui, pal().muted, "ℹ", t(164), times(local, cloud)),
    }
    ui.add_space(4.0);
}

/// On the first start (new `dbData.db`): the game executable next to the launcher, if any.
fn first_run_game() -> Option<String> {
    // Debug builds only: force the dialog for UI screenshots.
    if cfg!(debug_assertions) {
        if let Ok(p) = std::env::var("PP2_FIRST_RUN_EXE") {
            return Some(p);
        }
    }
    if !crate::db::FIRST_RUN.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let exe = std::env::current_exe().ok()?.parent()?.join("TestDrive2.exe");
    crate::info!("First start, game next to the launcher: {}", exe.is_file());
    exe.is_file().then(|| exe.to_string_lossy().to_string())
}

/// `CreateProfileView.SaveProfile`
fn save_profile(e: &mut ProfileEdit) -> bool {
    let name = e.name.trim().replace(' ', "-");
    if name.is_empty() || e.path.is_empty() {
        winutil::message_async(fmt(&t(46), &[&name, &t(233)]), "Project Paradise 2", Icon::Error);
        return false;
    }
    match GameProfile::create(&name, &e.path, &e.args) {
        Ok(mut p) => {
            p.LAAEnabled = e.laa;
            p.UseMoreCores = e.cores;
            p.HighPrio = e.prio;
            p.VehicleDirt = e.dirt;
            p.VehicleDamage = e.damage;
            p.OnlineMode = e.online;
            p.Usermods = std::mem::take(&mut e.usermods);
            if p.is_tdu2() {
                profile::edit_exe(0x00AE_0494, p.VehicleDirt, &p.Gamepath);
                profile::edit_exe(0x00AE_0484, p.VehicleDamage, &p.Gamepath);
                apply_profile_paths(&p);
            }
            if let Some(old) = &e.original_name {
                if *old != p.Profilename {
                    let _ = std::fs::remove_file(profile::profile_file(old));
                }
            }
            let ok = p.save();
            crate::startup::reload_profiles();
            if ok {
                winutil::message_async(fmt(&t(45), &[&p.Profilename]), "Project Paradise 2", Icon::Info);
            }
            ok
        }
        Err(err) => {
            winutil::message_async(fmt(&t(46), &[&name, &err]), "Project Paradise 2", Icon::Error);
            false
        }
    }
}
