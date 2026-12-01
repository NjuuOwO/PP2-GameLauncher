//! The launcher window (egui). Replaces the WPF views (`MainWindow`, `Views/*`).
//! The UI thread never blocks on the network: workers update shared state and request repaints.

use crate::constants::{backups_dir, DOCUMENTS_FOLDER, LAUNCHER_VERSION, LOGO_PNG, SAVE_FOLDER};
use crate::lang::{fmt, t, tip};
use crate::mods::{self, ModEntry, BROWSER, INSTALL};
use crate::profile::{self, GameProfile, BUILD_PACKED, GT_TDU1, GT_TDU2, GT_TDU2DEV};
use crate::registry::{self, AudioMode};
use crate::state::{self, lock, Fetch, NavRequest};
use crate::update::{self, UI as UPDATE_UI};
use crate::winutil::{self, Icon};
use eframe::egui::{self, Color32, FontId, Margin, RichText, Rounding, Sense, Stroke, TextureHandle, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

const BG: Color32 = Color32::from_rgb(0x20, 0x23, 0x2B);
const SIDEBAR: Color32 = Color32::from_rgb(0x19, 0x1B, 0x22);
const PANEL: Color32 = Color32::from_rgb(0x2A, 0x2E, 0x38);
const TEXT: Color32 = Color32::from_rgb(0xF1, 0xF1, 0xF1);
const MUTED: Color32 = Color32::from_rgb(0xB4, 0xA5, 0xA5);
const ACCENT: Color32 = Color32::from_rgb(0x27, 0xF5, 0xE0);
const RED: Color32 = Color32::from_rgb(0xD9, 0x41, 0x41);
const GREEN: Color32 = Color32::from_rgb(0x3C, 0xB3, 0x71);
const ORANGE: Color32 = Color32::from_rgb(0xFF, 0xA5, 0x00);
const WHEAT: Color32 = Color32::from_rgb(0xF5, 0xDE, 0xB3);
const OLIVE: Color32 = Color32::from_rgb(0x8F, 0xB0, 0x4A);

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

struct LauncherUpdateState {
    progress: f32,
    done: bool,
    failed: bool,
    started: bool,
}

static LUPDATE: Mutex<LauncherUpdateState> = Mutex::new(LauncherUpdateState { progress: 0.0, done: false, failed: false, started: false });

static ABOUT_STARTED: LazyLock<Mutex<bool>> = LazyLock::new(|| Mutex::new(false));

pub struct App {
    view: View,
    logo: TextureHandle,
    avatar: Option<(u64, TextureHandle)>,
    mod_tex: HashMap<(u64, usize), TextureHandle>,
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
    audio: Option<AudioMode>,
    cjk_loaded: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        state::set_ctx(ctx.clone());
        style(ctx);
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
            audio: None,
            cjk_loaded: false,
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
        if want == self.cjk_loaded {
            return;
        }
        let mut fonts = egui::FontDefinitions::default();
        if want {
            let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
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
        ctx.set_fonts(fonts);
        self.cjk_loaded = want;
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
            let page = lock(&BROWSER).page;
            mods::load_page(page);
        }
        if v == View::Home {
            crate::startup::refresh_home();
        }
        self.view = v;
    }
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(0x16, 0x18, 0x1E);
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = Color32::from_rgb(0x1E, 0x7F, 0x76);
    v.widgets.inactive.weak_bg_fill = PANEL;
    // bg_fill/bg_stroke draw checkbox boxes, sliders and text fields – keep them visible on cards.
    v.widgets.inactive.bg_fill = Color32::from_rgb(0x16, 0x18, 0x1E);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x55, 0x5B, 0x6B));
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x36, 0x3B, 0x48);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x1E, 0x7F, 0x76);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.noninteractive] {
        w.rounding = Rounding::same(6.0);
    }
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.item_spacing = Vec2::new(10.0, 8.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(24.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0));
    });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none().fill(PANEL).rounding(10.0).inner_margin(Margin::same(14.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn heading(ui: &mut egui::Ui, s: impl Into<String>) {
    ui.label(RichText::new(s.into()).size(24.0).strong().color(TEXT));
    ui.add_space(6.0);
}

fn primary_button(ui: &mut egui::Ui, text: impl Into<String>, size: Vec2) -> egui::Response {
    ui.add_sized(size, egui::Button::new(RichText::new(text.into()).size(18.0).strong().color(Color32::BLACK)).fill(ACCENT))
}

fn open_dir_or_warn(path: &Path) {
    if !winutil::open_folder(path) {
        winutil::message_async(format!("Folder not exist:\n{}", path.display()), "Project Paradise 2", Icon::Error);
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

fn start_launcher_update_download() {
    {
        let mut s = lock(&LUPDATE);
        if s.started {
            return;
        }
        s.started = true;
    }
    std::thread::spawn(|| {
        crate::info!("Start loading Updater as Type: {}", crate::constants::LAUNCHER_BUILD);
        let dest = updater_path();
        let _ = std::fs::remove_file(&dest);
        let url = format!("https://cdn.project-paradise2.de/launcherfiles/new/Updater/{}.exe", crate::constants::LAUNCHER_BUILD);
        let res = crate::net::download_to(&url, &dest, |got, total| {
            lock(&LUPDATE).progress = if total > 0 { got as f32 / total as f32 } else { 0.0 };
            state::repaint();
        });
        let mut s = lock(&LUPDATE);
        s.done = res.is_ok();
        s.failed = res.is_err();
        drop(s);
        state::repaint();
    });
}

fn updater_path() -> PathBuf {
    let dir = crate::db::get(|d| d.Usersettings.Gamedirectory.clone());
    let dir = if dir.is_empty() {
        std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
    } else {
        PathBuf::from(dir)
    };
    dir.join("updater.exe")
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(BG).to_array()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Window close / Alt+F4 (the borderless window has no system menu, so handle the keys too).
        let alt_f4 = ctx.input(|i| i.modifiers.alt && i.key_pressed(egui::Key::F4));
        if ctx.input(|i| i.viewport().close_requested()) || alt_f4 {
            if alt_f4 && state::status().game_running && !winutil::ask(&t(190), "Project Paradise 2") {
                return;
            }
            crate::game::close_launcher();
        }
        if let Some(req) = lock(&state::NAV).take() {
            match req {
                NavRequest::LauncherUpdate => self.go(View::LauncherUpdate),
            }
        }
        self.sidebar(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(Margin { left: 24.0, right: 24.0, top: 8.0, bottom: 16.0 }))
            .show(ctx, |ui| {
                self.title_bar(ui, ctx);
                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(format!("{:?}", self.view)).show(ui, |ui| {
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
        // Keep progress views lively while workers run.
        if lock(&UPDATE_UI).running || lock(&INSTALL).running {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

// ============================================================================ chrome

impl App {
    /// In-window notification (automatic cloud sync), top right, 12 s or until closed.
    fn toast(&mut self, ctx: &egui::Context) {
        let Some((text, ok, age)) = lock(&state::TOAST).as_ref().map(|t| (t.text.clone(), t.ok, t.since.elapsed())) else { return };
        if age > std::time::Duration::from_secs(12) {
            *lock(&state::TOAST) = None;
            return;
        }
        let color = if ok { GREEN } else { ORANGE };
        egui::Area::new(egui::Id::new("toast")).anchor(egui::Align2::RIGHT_TOP, [-20.0, 48.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::none()
                .fill(lerp_color(BG, color, 0.22))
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
                    ui.add(egui::Label::new(RichText::new(&text).size(14.0).color(TEXT)).wrap());
                });
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
    fn title_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click_and_drag());
        if resp.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let btn = Vec2::new(36.0, 26.0);
        let close_rect = egui::Rect::from_min_size(egui::pos2(rect.right() - btn.x, rect.top() + 4.0), btn);
        let min_rect = close_rect.translate(Vec2::new(-btn.x - 6.0, 0.0));
        if ui.put(min_rect, egui::Button::new("—").frame(false)).on_hover_text("Minimize").clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if ui.put(close_rect, egui::Button::new(RichText::new("×").size(22.0).color(RED)).frame(false)).on_hover_text(t(7)).clicked() {
            crate::game::close_launcher();
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("nav")
            .exact_width(232.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(SIDEBAR).inner_margin(Margin::symmetric(16.0, 14.0)))
            .show(ctx, |ui| {
                let (r, drag) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 170.0), Sense::click_and_drag());
                if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                let logo_rect = egui::Rect::from_center_size(r.center(), Vec2::splat(160.0));
                egui::Image::from_texture(egui::load::SizedTexture::from_handle(&self.logo)).paint_at(ui, logo_rect);
                ui.add_space(8.0);
                let items: [(usize, View); 6] = [
                    (1, View::Home),
                    (2, View::Settings),
                    (3, View::Profiles),
                    (4, View::Service),
                    (5, View::Info),
                    (6, View::About),
                ];
                for (text, v) in items {
                    let selected = self.view == v
                        || (v == View::Profiles && self.view == View::ProfileEdit)
                        || (v == View::Profiles
                            && matches!(self.view, View::ModBrowser | View::ModDetail(_) | View::InstalledMods | View::GameUpdate));
                    let label = RichText::new(t(text)).size(17.0).color(if selected { ACCENT } else { TEXT });
                    let b = egui::Button::new(label).fill(if selected { PANEL } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).min_size(Vec2::new(200.0, 40.0));
                    if ui.add(b).clicked() {
                        self.go(v);
                    }
                }
                let b = egui::Button::new(RichText::new(t(7)).size(17.0).color(RED)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(Vec2::new(200.0, 40.0));
                if ui.add(b).clicked() {
                    crate::game::close_launcher();
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    let year = winutil::local_time().year;
                    ui.label(RichText::new(format!("v{LAUNCHER_VERSION} (Rust)")).size(11.0).color(MUTED));
                    ui.label(RichText::new(format!("© 2022 - {year} Project Paradise 2")).size(11.0).color(MUTED));
                    ui.add_space(12.0);
                    let (name, rev, working) = {
                        let s = state::status();
                        (s.discord_name.clone(), s.discord_avatar_rev, s.working)
                    };
                    if working {
                        ui.spinner();
                    }
                    if !name.is_empty() {
                        if self.avatar.as_ref().map(|(r, _)| *r) != Some(rev) {
                            if let Some(img) = state::status().discord_avatar.clone() {
                                self.avatar = Some((rev, ctx.load_texture("avatar", img, egui::TextureOptions::LINEAR)));
                            }
                        }
                        ui.separator();
                        ui.add_space(4.0);
                        // Own fixed-height row: `horizontal` inside a bottom-up layout overlapped the footer.
                        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 40.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if let Some((_, tex)) = &self.avatar {
                                ui.add(egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex)).fit_to_exact_size(Vec2::splat(36.0)).rounding(18.0));
                            }
                            ui.label(RichText::new(name).size(15.0).strong());
                        });
                        ui.add_space(4.0);
                    }
                });
            });
    }
}

// ============================================================================ pages

impl App {
    fn home(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(1));
        // Server status (click to refresh)
        let (lamp, text) = match &state::status().server {
            Fetch::Ready(s) => (GREEN, format!("{}{}", t(115), s.playercount)),
            Fetch::Failed => (RED, t(116)),
            Fetch::Loading => (MUTED, "…".to_string()),
        };
        let r = ui
            .horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 6.0, lamp);
                ui.add(egui::Label::new(RichText::new(text).size(16.0)).sense(Sense::click()))
            })
            .inner;
        if r.on_hover_text(t(8)).clicked() {
            crate::startup::refresh_home();
            crate::startup::reload_profiles();
        }
        ui.add_space(8.0);

        // News
        card(ui, |ui| {
            let news = match &state::status().news {
                Fetch::Ready(n) => Some(n.clone()),
                _ => None,
            };
            match news {
                None => {
                    ui.spinner();
                }
                Some(n) if n.is_empty() => {
                    ui.label(RichText::new("No News").size(20.0).strong());
                    ui.label("No news entries available.");
                }
                Some(n) => {
                    self.news_index = self.news_index.min(n.len() - 1);
                    let cur = &n[self.news_index];
                    let date = cur.Date.get(..10).unwrap_or(&cur.Date);
                    ui.label(RichText::new(format!("{} - {date}", cur.Title)).size(20.0).strong().color(ACCENT));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(300.0).id_salt("news").show(ui, |ui| {
                        ui.label(RichText::new(cur.Content.replace("\r\n", "\n")).size(15.0));
                    });
                    if n.len() > 1 {
                        ui.horizontal(|ui| {
                            if ui.add_enabled(self.news_index > 0, egui::Button::new("◀")).clicked() {
                                self.news_index -= 1;
                            }
                            ui.label(format!("{} / {}", self.news_index + 1, n.len()));
                            if ui.add_enabled(self.news_index + 1 < n.len(), egui::Button::new("▶")).clicked() {
                                self.news_index += 1;
                            }
                        });
                    }
                }
            }
        });
        ui.add_space(12.0);

        // Profile + play
        let profiles: Vec<String> = state::profiles().iter().map(|p| p.Profilename.clone()).collect();
        card(ui, |ui| {
            if profiles.is_empty() {
                ui.label(t(140));
                if ui.button(t(18)).clicked() {
                    self.edit = ProfileEdit::new();
                    self.go(View::ProfileEdit);
                }
                return;
            }
            ui.horizontal(|ui| {
                let mut sel = crate::db::get(|d| d.Usersettings.SelectedProfile).clamp(0, profiles.len() as i32 - 1) as usize;
                let before = sel;
                egui::ComboBox::from_id_salt("profile").width(320.0).selected_text(&profiles[sel]).show_ui(ui, |ui| {
                    for (i, p) in profiles.iter().enumerate() {
                        ui.selectable_value(&mut sel, i, p);
                    }
                });
                if sel != before || crate::db::get(|d| d.Usersettings.SelectedProfile) as usize != sel {
                    crate::db::update(|d| d.Usersettings.SelectedProfile = sel as i32);
                    if let Some(p) = state::current_profile() {
                        apply_profile_paths(&p);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (can_run, running) = {
                        let s = state::status();
                        (s.can_run, s.game_running)
                    };
                    if running {
                        ui.add_enabled(false, egui::Button::new(RichText::new(t(0)).size(18.0)).min_size(Vec2::new(200.0, 48.0)));
                        ui.spinner();
                    } else if can_run {
                        if primary_button(ui, t(0), Vec2::new(200.0, 48.0)).clicked() {
                            crate::game::run_game();
                        }
                    } else {
                        ui.spinner();
                        ui.label(RichText::new("Network test…").color(MUTED));
                    }
                });
            });
        });
    }

    fn settings(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        heading(ui, t(2));
        card(ui, |ui| {
            egui::Grid::new("settings").num_columns(2).spacing([40.0, 14.0]).show(ui, |ui| {
                let mut s = crate::db::get(|d| d.Usersettings.clone());
                ui.label(t(13));
                if ui.checkbox(&mut s.DiscordRPC, "").on_hover_text(tip(0)).changed() {
                    crate::db::update(|d| d.Usersettings.DiscordRPC = s.DiscordRPC);
                    if s.DiscordRPC {
                        crate::discord::init();
                        crate::discord::set(crate::discord::Presence::Start);
                    } else {
                        crate::discord::stop();
                    }
                }
                ui.end_row();
                ui.label(t(14));
                if ui.checkbox(&mut s.Autoupdatecheck, "").on_hover_text(tip(1)).changed() {
                    crate::db::update(|d| d.Usersettings.Autoupdatecheck = s.Autoupdatecheck);
                }
                ui.end_row();
                ui.label(t(15));
                if ui.checkbox(&mut s.UpnpWorker, "").on_hover_text(tip(2)).changed() {
                    crate::db::update(|d| d.Usersettings.UpnpWorker = s.UpnpWorker);
                    if !s.UpnpWorker {
                        std::thread::spawn(crate::nat::remove_mapping);
                    }
                }
                ui.end_row();
                ui.label(t(16));
                let mut lid = s.LangId.clamp(0, crate::lang::DISPLAY_NAMES.len() as i32 - 1) as usize;
                let before = lid;
                let name = |i: usize| if i == 15 { "Chinese" } else { crate::lang::DISPLAY_NAMES[i] };
                egui::ComboBox::from_id_salt("lang").width(220.0).selected_text(name(lid)).show_ui(ui, |ui| {
                    for i in 0..crate::lang::DISPLAY_NAMES.len() {
                        ui.selectable_value(&mut lid, i, name(i));
                    }
                })
                .response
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
                    AudioMode::DirectSound => "Standard (DirectSound)",
                    AudioMode::XAudio2 => "Advanced (XAudio2)",
                };
                egui::ComboBox::from_id_salt("audio").width(220.0).selected_text(aname(audio)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut audio, AudioMode::DirectSound, aname(AudioMode::DirectSound));
                    ui.selectable_value(&mut audio, AudioMode::XAudio2, aname(AudioMode::XAudio2));
                })
                .response
                .on_hover_text(tip(4));
                if audio != before {
                    registry::set_audio_mode(audio);
                    self.audio = Some(registry::audio_mode());
                }
                ui.end_row();
                ui.label("Launcher logging");
                if ui.checkbox(&mut s.Launcherlogging, "").changed() {
                    crate::db::update(|d| d.Usersettings.Launcherlogging = s.Launcherlogging);
                }
                ui.end_row();
            });
        });
        ui.add_space(8.0);
        if ui.button("Log").on_hover_text("Open the launcher log folder").clicked() {
            open_dir_or_warn(&DOCUMENTS_FOLDER.join("Log"));
        }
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
                        ui.label(RichText::new(&p.Profilename).size(18.0).strong().color(ACCENT));
                        ui.label(
                            RichText::new(format!(
                                "{} – {}{} – {}",
                                profile::gametype_name(p.Gametype),
                                profile::build_name(p.Build),
                                if p.SteamBuild { " (Steam)" } else { "" },
                                p.ProductVersion
                            ))
                            .color(MUTED),
                        );
                        ui.label(RichText::new(&p.Gamepath).size(12.0).color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(RichText::new("🗑").color(RED)).on_hover_text("Delete").clicked() {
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
            if winutil::ask(&format!("Delete profile \"{name}\"?"), "Project Paradise 2") {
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
        card(ui, |ui| {
            egui::Grid::new("pe").num_columns(2).spacing([20.0, 10.0]).show(ui, |ui| {
                ui.label(t(21));
                ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(380.0));
                ui.end_row();
                ui.label(t(29));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut e.path).desired_width(380.0).interactive(false));
                    if ui.button("…").on_hover_text(tip(12)).clicked() {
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
        ui.add_space(8.0);

        if !e.path.is_empty() {
            card(ui, |ui| {
                let expected = if gt == GT_TDU1 { "MC 1.66 A" } else { "TDU2 DLC2 v034" };
                match &e.version {
                    Some(v) => {
                        ui.horizontal(|ui| {
                            ui.label(t(35).trim_end());
                            let ok = v.product_version == expected;
                            ui.label(RichText::new(&v.product_version).color(if ok { GREEN } else { RED }));
                            if !ok {
                                ui.label(t(40));
                            }
                        });
                        ui.label(fmt(&t(36), &[&v.file_version]));
                    }
                    None => {
                        ui.label(RichText::new("No Valid Gamepath selected").color(RED));
                    }
                }
                ui.label(fmt(&t(37), &[&e.base_dir()]));
                let size = *lock(&e.size);
                ui.label(fmt(&t(38), &[&size.map(|s| crate::net::format_file_size(s as i64)).unwrap_or_else(|| "…".into())]));
                let kind = match gt {
                    GT_TDU1 => fmt(&t(39), &[&"TDU1", &"Packed", &"Standalone"]),
                    GT_TDU2 | GT_TDU2DEV => fmt(
                        &t(39),
                        &[&"TDU2", &profile::build_name(e.build), &if e.steam { "Steamspiel" } else { "Standalone" }],
                    ),
                    _ => fmt(&t(39), &[&"?", &"?", &"?"]),
                };
                ui.label(kind);
            });
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut e.laa, t(23)).on_hover_text(tip(6));
                    ui.checkbox(&mut e.cores, t(24)).on_hover_text(tip(7));
                    ui.checkbox(&mut e.prio, t(25)).on_hover_text(tip(8));
                    if gt == GT_TDU2 || gt == GT_TDU2DEV {
                        ui.checkbox(&mut e.dirt, t(26)).on_hover_text(tip(9));
                        ui.checkbox(&mut e.damage, t(27)).on_hover_text(tip(10));
                        ui.checkbox(&mut e.online, t(28)).on_hover_text(tip(11));
                    }
                });
            });
        }
        ui.add_space(10.0);
        let mut next = None;
        ui.horizontal_wrapped(|ui| {
            let base = PathBuf::from(e.base_dir());
            if !e.path.is_empty() {
                if ui.button(t(30)).on_hover_text(tip(13)).clicked() {
                    open_dir_or_warn(&base);
                }
            }
            let tdu2_packed = (gt == GT_TDU2 || gt == GT_TDU2DEV) && e.build == BUILD_PACKED && e.original_name.is_some();
            if tdu2_packed {
                if ui.button(t(33)).on_hover_text(tip(14)).clicked() {
                    crate::db::update(|d| {
                        d.Usersettings.Gamedirectory = base.to_string_lossy().to_string();
                        d.Usersettings.ExePath = e.path.clone();
                    });
                    next = Some(View::GameUpdate);
                }
                if ui.button(t(31)).on_hover_text(tip(15)).clicked() {
                    if base.is_dir() {
                        let _ = std::fs::write(base.join("GamePC.cpr"), crate::constants::GAMEPC_CPR);
                        winutil::message_async(t(42), "Project Paradise 2 - Server Connection", Icon::Info);
                    } else {
                        winutil::message_async(t(43), "Project Paradise 2 - Server Connection", Icon::Error);
                    }
                }
                if ui.button(t(32)).on_hover_text(tip(16)).clicked() {
                    crate::db::update(|d| d.Usersettings.Gamedirectory = base.to_string_lossy().to_string());
                    next = Some(View::ModBrowser);
                }
            }
            if primary_button(ui, t(34), Vec2::new(140.0, 34.0)).on_hover_text(tip(17)).clicked() && save_profile(e) {
                next = Some(View::Profiles);
            }
            if ui.button(t(9)).clicked() {
                next = Some(View::Profiles);
            }
        });
        if let Some(v) = next {
            self.go(v);
        }
    }

    fn service(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(4));
        let (logged_in, busy, info, compare, progress, last_auto) = {
            let c = lock(&crate::cloud::CLOUD);
            (c.logged_in, c.busy, c.info.clone(), c.compare.clone(), c.progress.clone(), c.last_auto.clone())
        };
        card(ui, |ui| {
            ui.label(RichText::new(t(64)).size(18.0).strong().color(ACCENT));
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
                    if breathing_button(ui, t(70), ACCENT, local_newer && !busy, !busy).on_hover_text(tip(27)).clicked() {
                        crate::cloud::upload();
                    }
                    if breathing_button(ui, t(71), ORANGE, cloud_newer && !busy, !busy).on_hover_text(tip(26)).clicked() {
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
            if ui.checkbox(&mut auto, t(165)).changed() {
                crate::cloud::set_auto_sync(auto);
                self.auto_sync = Some(auto);
            }
            if !last_auto.is_empty() {
                ui.label(RichText::new(fmt(&t(168), &[&last_auto])).size(13.0).color(MUTED));
            }
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            let mut s = crate::db::get(|d| d.Usersettings.clone());
            if ui.checkbox(&mut s.LocalBackup, "Local Backup").on_hover_text(tip(21)).changed() {
                crate::db::update(|d| d.Usersettings.LocalBackup = s.LocalBackup);
                if s.LocalBackup {
                    let _ = std::fs::create_dir_all(backups_dir());
                }
            }
            if s.LocalBackup {
                ui.horizontal(|ui| {
                    let names = ["On Start", "On Close"];
                    let mut bt = s.BackupType.min(1) as usize;
                    let before = bt;
                    egui::ComboBox::from_id_salt("bt").selected_text(names[bt]).show_ui(ui, |ui| {
                        ui.selectable_value(&mut bt, 0, names[0]);
                        ui.selectable_value(&mut bt, 1, names[1]);
                    })
                    .response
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
        card(ui, |ui| {
            ui.label(RichText::new(t(171)).size(18.0).strong().color(ACCENT));
            if list.is_empty() {
                ui.label(RichText::new(t(176)).color(MUTED));
                return;
            }
            egui::ScrollArea::vertical().id_salt("backups").max_height(230.0).show(ui, |ui| {
                egui::Grid::new("backups_grid").num_columns(5).spacing([18.0, 6.0]).striped(true).show(ui, |ui| {
                    for b in &list {
                        let color = if b.name.starts_with("SaveBefore") { WHEAT } else { TEXT };
                        ui.label(RichText::new(&b.name).monospace().size(13.0).color(color));
                        ui.label(RichText::new(&b.modified).size(13.0));
                        ui.label(RichText::new(crate::net::format_bytes(b.size as i64)).size(13.0).color(MUTED));
                        if ui.add_enabled(!busy, egui::Button::new(t(172))).clicked() {
                            restore = Some(b.clone());
                        }
                        // Trash icon; the first click turns it into a red "confirm delete" button.
                        if confirming.as_ref() == Some(&b.path) {
                            let confirm = egui::Button::new(RichText::new(format!("🗑 {}", t(191))).strong().color(Color32::WHITE)).fill(RED);
                            if ui.add_enabled(!busy, confirm).clicked() {
                                delete = Some(b.clone());
                            }
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                        } else if ui.add_enabled(!busy, egui::Button::new(RichText::new("🗑").color(RED))).on_hover_text(t(191)).clicked() {
                            self.confirm_delete = Some((b.path.clone(), std::time::Instant::now()));
                        }
                        ui.end_row();
                    }
                });
            });
        });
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
        heading(ui, t(5));
        let hw = lock(&crate::hwinfo::INFO).clone();
        let build = std::env::current_exe().ok().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok());
        let build = build
            .and_then(|b| b.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| format!("{} days ago", (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs().saturating_sub(d.as_secs())) / 86400))
            .unwrap_or_default();
        card(ui, |ui| {
            ui.label(RichText::new(format!("Launcher {LAUNCHER_VERSION} (Rust) – build {build}")).color(MUTED));
            let Some(hw) = hw else {
                ui.spinner();
                return;
            };
            egui::Grid::new("info").num_columns(2).spacing([24.0, 12.0]).striped(false).show(ui, |ui| {
                for (k, v) in [
                    ("OS", hw.os.clone()),
                    ("CPU", hw.cpu.clone()),
                    ("RAM", hw.ram.clone()),
                    ("GPU", hw.gpu.clone()),
                    ("Displays", hw.displays.clone()),
                    ("Network", crate::hwinfo::network_text()),
                    ("Visual C++", hw.vc.clone()),
                ] {
                    ui.label(RichText::new(k).strong().color(ACCENT));
                    ui.label(v);
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        if ui.button("📋 Copy to Clipboard").clicked() {
            ctx.output_mut(|o| o.copied_text = crate::hwinfo::clipboard_report());
            winutil::message_async("Hardware information has been copied to the clipboard.", "Project Paradise 2 - Infocreator", Icon::Info);
        }
        if ui.button(format!("🗒 {}", t(180))).clicked() {
            let (text, lines) = crate::logger::report_text();
            ctx.output_mut(|o| o.copied_text = text);
            winutil::message_async(fmt(&t(181), &[&lines]), "Project Paradise 2 - Infocreator", Icon::Info);
        }
    }

    fn about(&mut self, ui: &mut egui::Ui) {
        heading(ui, t(6));
        let r = ui.add(egui::Label::new(RichText::new(t(138)).size(16.0)).sense(Sense::click()));
        if r.clicked() {
            self.about_clicks += 1;
            if self.about_clicks == 7 {
                winutil::message_async("Congratulations! You found the Easter Egg! 🎉", "Easter Egg Found!", Icon::Info);
                winutil::shell_open("https://cdn.project-paradise2.de/Requests/easteregg.html");
            }
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for (label, url) in [
                ("GitHub", "https://github.com/Project-Paradise-2"),
                ("Website", "https://project-paradise2.de/"),
                ("Facebook", "https://www.facebook.com/tdupp2"),
                ("YouTube", "https://www.youtube.com/@ProjectParadise2"),
                ("X", "https://x.com/ProjParadise2"),
                ("Bug Tracker", "https://bug.project-paradise2.de/"),
            ] {
                if ui.button(label).clicked() {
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
                    ui.label(RichText::new("Unable to load the team list.").color(MUTED));
                }
                Fetch::Ready(s) => {
                    for (title, list) in [("Team Members:", &s.Team), ("Patreons:", &s.Patreons), ("Discord Booster:", &s.Booster)] {
                        ui.label(RichText::new(title).strong().color(ACCENT));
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
        ui.label(RichText::new(&gamedir).size(12.0).color(MUTED));
        if status_visible && !status.is_empty() {
            ui.label(RichText::new(status).size(16.0).color(ACCENT));
        }
        // Fixed width so the bars do not resize with their text.
        let w = ui.available_width();
        ui.add(egui::ProgressBar::new(total).text(total_text).desired_width(w));
        if dl > 0.0 || !dl_text.is_empty() {
            ui.add(egui::ProgressBar::new(dl).text(dl_text).desired_width(w));
        }
        ui.add_space(6.0);
        egui::Frame::none().fill(Color32::from_rgb(0x12, 0x14, 0x19)).rounding(8.0).inner_margin(Margin::same(10.0)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("console").max_height(300.0).auto_shrink([false, false]).stick_to_bottom(true).show_rows(
                ui,
                18.0,
                lines.len(),
                |ui, range| {
                    for (msg, kind) in &lines[range] {
                        let c = match kind {
                            0 => ORANGE,
                            1 => GREEN,
                            2 => RED,
                            3 => Color32::from_rgb(0, 100, 0),
                            4 => Color32::from_rgb(139, 0, 0),
                            6 => Color32::from_rgb(0x8A, 0xB4, 0xF8),
                            _ => WHEAT,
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
            if ui.add_enabled(!running, egui::Button::new(t(159))).clicked() {
                update::start(false);
            }
            if !running && primary_button(ui, t(153), Vec2::new(240.0, 32.0)).clicked() {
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
            ui.label(RichText::new(t(148)).size(18.0).strong().color(ACCENT));
            ui.label(RichText::new(t(149)).size(13.0).color(MUTED));
            ui.add_space(4.0);
            if patterns.is_empty() {
                ui.label(RichText::new(t(162)).color(MUTED));
            }
            for p in &patterns {
                ui.horizontal(|ui| {
                    if ui.add_enabled(!running, egui::Button::new(RichText::new("🗑").color(RED))).clicked() {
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
                                None => winutil::message_async(format!("The file must be inside the game folder:
{gamedir}"), "Project Paradise 2", Icon::Warning),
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
                        if ui.button(t(154)).clicked() {
                            crate::exclusions::add(&gamedir, f);
                        }
                        ui.label(RichText::new(f).monospace().color(ORANGE));
                    });
                }
            }
        });
    }

    fn launcher_update(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Launcher Update");
        let news = state::status().launcher_news.clone();
        let mut parts = news.splitn(2, '|');
        let online = parts.next().unwrap_or("").to_string();
        let changelog = parts.next().unwrap_or("").to_string();
        let (progress, done, failed, started) = {
            let s = lock(&LUPDATE);
            (s.progress, s.done, s.failed, s.started)
        };
        let ready = if done { "(ready for update)" } else { "" };
        ui.label(format!("Local Version: {LAUNCHER_VERSION}  Online: {online} {ready}"));
        card(ui, |ui| {
            ui.label(format!("Launcher Update:\n\n{changelog}"));
        });
        ui.add_space(8.0);
        if failed {
            ui.label(RichText::new("Failed load Updater, Perform Manual Update").color(RED));
        } else if started && !done {
            ui.add(egui::ProgressBar::new(progress).show_percentage());
        }
        ui.horizontal(|ui| {
            // The updater is only downloaded after an explicit click (the C# launcher started the
            // ~140 MB download into the game folder as soon as this page opened).
            if !started && primary_button(ui, "Download update", Vec2::new(200.0, 36.0)).clicked() {
                start_launcher_update_download();
            }
            if done && primary_button(ui, "Update", Vec2::new(160.0, 36.0)).clicked() {
                let path = updater_path();
                if !winutil::shell_runas(&path.to_string_lossy()) {
                    crate::error!("Failed to start updater");
                }
                crate::game::close_launcher();
            }
            if ui.button("Skip").clicked() {
                self.go(View::Home);
            }
        });
    }

    fn mod_texture(&mut self, ctx: &egui::Context, gen: u64, idx: usize, entry: &ModEntry) -> Option<TextureHandle> {
        if let Some(t) = self.mod_tex.get(&(gen, idx)) {
            return Some(t.clone());
        }
        let img = entry.image.clone()?;
        let tex = ctx.load_texture(format!("mod-{gen}-{idx}"), img, egui::TextureOptions::LINEAR);
        self.mod_tex.retain(|(g, _), _| *g == gen);
        self.mod_tex.insert((gen, idx), tex.clone());
        Some(tex)
    }

    fn mod_browser(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        heading(ui, t(32));
        let (entries, status, page, total, gen, loading) = {
            let b = lock(&BROWSER);
            (b.entries.clone(), b.status.clone(), b.page, b.total, b.generation, b.loading)
        };
        let profile = state::current_profile();
        ui.horizontal(|ui| {
            if ui.button(t(9)).clicked() {
                self.go(View::ProfileEdit);
            }
            if ui.button(t(131)).clicked() {
                self.installed_page = 0;
                self.go(View::InstalledMods);
            }
            ui.label(RichText::new(status).color(MUTED));
            if loading {
                ui.spinner();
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
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, 210.0), Sense::click());
                let painter = ui.painter_at(rect);
                let hovered = resp.hovered();
                painter.rect(rect, 10.0, if hovered { Color32::from_rgb(0x36, 0x3B, 0x48) } else { PANEL }, Stroke::NONE);
                match e {
                    None => {
                        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "…", FontId::proportional(24.0), MUTED);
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
                                    OLIVE
                                } else {
                                    ORANGE
                                }
                            }
                            _ => WHEAT,
                        };
                        let galley = ui.painter().layout(name.clone(), FontId::proportional(13.0), color, card_w - 16.0);
                        painter.galley(egui::pos2(rect.left() + 8.0, img_rect.bottom() + 6.0), galley, color);
                        // Queue checkbox in the image corner (on top of the card, so it wins the click).
                        let mut selected = mods::queued(name);
                        if selected {
                            painter.rect_stroke(rect, 10.0, Stroke::new(2.0_f32, ACCENT));
                        }
                        // Drawn by hand: `ui.put` would move the layout cursor and stagger the cards.
                        let cb = egui::Rect::from_min_size(egui::pos2(img_rect.right() - 30.0, img_rect.top() + 6.0), Vec2::splat(24.0));
                        let r = ui.interact(cb, ui.id().with(("queue", gen, i)), Sense::click()).on_hover_text(t(196));
                        let fill = if selected { ACCENT } else if r.hovered() { Color32::from_black_alpha(220) } else { Color32::from_black_alpha(170) };
                        painter.rect(cb, 6.0, fill, Stroke::new(1.5_f32, if selected { ACCENT } else { TEXT }));
                        if selected {
                            painter.text(cb.center(), egui::Align2::CENTER_CENTER, "✔", FontId::proportional(16.0), Color32::BLACK);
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
        let last = mods::last_page(total);
        ui.horizontal(|ui| {
            if ui.add_enabled(page > 0 && !loading, egui::Button::new("◀")).clicked() {
                mods::load_page(page - 1);
            }
            ui.label(format!("{} | {}", page + 1, last + 1));
            if ui.add_enabled(page < last && !loading, egui::Button::new("▶")).clicked() {
                mods::load_page(page + 1);
            }
        });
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
                ui.label(RichText::new(fmt(&t(193), &[&queue.len()])).size(17.0).strong().color(ACCENT));
                if queue.is_empty() {
                    ui.label(RichText::new(t(198)).color(MUTED));
                    return;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!busy, egui::Button::new(t(195))).clicked() {
                        mods::queue_clear();
                    }
                    if breathing_button(ui, t(194), ACCENT, !busy, !busy).clicked() {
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
                        egui::Frame::none().fill(if n % 2 == 0 { BG } else { PANEL }).rounding(4.0).inner_margin(Margin::symmetric(8.0, 2.0)).show(ui, |ui| {
                            ui.set_width(width - 30.0);
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!busy, egui::Button::new(RichText::new("×").color(RED)).frame(false)).on_hover_text(t(197)).clicked() {
                                    mods::queue_toggle(e);
                                }
                                ui.label(RichText::new(&e.data.Modversion).size(12.0).color(MUTED));
                                ui.add(egui::Label::new(RichText::new(&e.data.Modname).size(13.0)).truncate());
                            });
                        });
                    }
                });
                if queue.len() > 4 {
                    ui.label(RichText::new(format!("⬇ {}", fmt(&t(200), &[&(queue.len() - 4)]))).size(12.0).color(MUTED));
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
                        ui.label(RichText::new(t(k)).color(ACCENT));
                        ui.label(v);
                        ui.end_row();
                    }
                });
            });
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new(t(119)).color(ACCENT));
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
            if primary_button(ui, t(126), Vec2::new(220.0, 40.0)).clicked() && !running {
                if state::current_profile().is_none() {
                    winutil::message_async(t(140), "Project Paradise 2 - Mod Manager", Icon::Warning);
                } else {
                    mods::install(entry.clone());
                }
            }
            let label = if mods::queued(&m.Modname) { format!("✔ {}", t(197)) } else { format!("+ {}", t(196)) };
            if ui.add_sized([200.0, 40.0], egui::Button::new(label)).clicked() {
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
        let updates: Vec<Arc<ModEntry>> = results
            .values()
            .filter_map(|s| match s {
                mods::ModStatus::Update { entry, .. } => Some(entry.clone()),
                _ => None,
            })
            .collect();
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new(t(9))).clicked() {
                self.go(View::ModBrowser);
            }
            if ui.add_enabled(!busy, egui::Button::new(t(69))).clicked() {
                mods::check_updates();
            }
            if !updates.is_empty() && breathing_button(ui, fmt(&t(185), &[&updates.len()]), ORANGE, !busy, !busy).clicked() {
                mods::update_all(updates.clone());
            }
            if checking {
                ui.spinner();
                ui.label(RichText::new(t(182)).color(MUTED));
            } else if !busy && updates.is_empty() && !results.is_empty() {
                ui.label(RichText::new(format!("✔ {}", t(188))).color(GREEN));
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
                        ui.label(RichText::new(format!("[{}] Installed: {}", m.Version, m.Installed)).size(13.0).color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!busy, egui::Button::new(RichText::new("🗑").color(RED))).clicked() {
                            remove = Some(i);
                        }
                        match results.get(&m.Name) {
                            Some(mods::ModStatus::Update { remote, entry }) => {
                                if ui.add_enabled(!busy, egui::Button::new(t(189))).clicked() {
                                    update_one = Some(entry.clone());
                                }
                                ui.label(RichText::new(fmt(&t(183), &[&m.Version, remote])).color(ORANGE));
                            }
                            Some(mods::ModStatus::UpToDate) => {
                                ui.label(RichText::new(format!("✔ {}", t(184))).color(GREEN));
                            }
                            Some(mods::ModStatus::NotFound) => {
                                ui.label(RichText::new(t(186)).color(MUTED));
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
    let fill = lerp_color(PANEL, color, 0.15 + 0.55 * phase);
    let stroke = lerp_color(PANEL, color, 0.5 + 0.5 * phase);
    let text_color = lerp_color(TEXT, Color32::BLACK, (phase - 0.35).max(0.0) * 1.4);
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
                    ui.label(RichText::new(d).size(13.0).color(TEXT));
                }
            });
    };
    let times = |l: &str, c: &str| Some(fmt(&t(146), &[&l, &c]));
    match c {
        Unknown => {}
        Same { local, cloud } => banner(ui, GREEN, "✔", t(144), times(local, cloud)),
        CloudNewer { local, cloud } => banner(ui, ORANGE, "☁", t(142), times(local, cloud)),
        LocalNewer { local, cloud } => banner(ui, ACCENT, "💾", t(143), times(local, cloud)),
        NoLocal => banner(ui, ORANGE, "☁", t(145), None),
        Conflict { local, cloud } => banner(ui, RED, "⚠", t(163), times(local, cloud)),
        NoHistory { local, cloud } => banner(ui, MUTED, "ℹ", t(164), times(local, cloud)),
    }
    ui.add_space(4.0);
}

/// `CreateProfileView.SaveProfile`
fn save_profile(e: &mut ProfileEdit) -> bool {
    let name = e.name.trim().replace(' ', "-");
    if name.is_empty() || e.path.is_empty() {
        winutil::message_async(fmt(&t(46), &[&name, &"Profile name / game path missing"]), "Project Paradise 2", Icon::Error);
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
