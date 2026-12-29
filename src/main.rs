use eframe::egui::{self, Align, Align2, Color32, Layout, Rect, RichText, Sense, UiBuilder, pos2, vec2};
use einbahn::engine::{Engine, Row, human, read_torrent};
use einbahn::meta::Source;
use einbahn::torrent::Phase;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use szene::{Mood, Scene};
use ui::*;

mod szene;
mod ui;
mod vpnapps;

fn main() -> eframe::Result {
    let rt = tokio::runtime::Runtime::new().expect("Tokio-Laufzeit");
    let _in_rt = rt.enter();
    let data = std::env::var_os("EINBAHN_DATA").map(Into::into).or_else(|| Some(dirs::data_dir()?.join("Einbahn"))).expect("Datenordner");
    let folder = dirs::download_dir().or_else(dirs::home_dir).expect("Benutzerordner");
    let engine = match Engine::start(data, folder, vec![]) {
        Ok(e) => e,
        Err(e) => {
            rfd::MessageDialog::new().set_title("Einbahn").set_description(format!("{e:#}")).show();
            return Ok(());
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([560.0, 780.0]).with_min_inner_size([540.0, 620.0]).with_drag_and_drop(true)
            // Mac: keine Titelleiste, der Weltraum läuft bis oben. Die drei Fensterknöpfe bleiben.
            .with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false)
            // Leer heißt: das Symbol aus der App behalten, sonst setzt egui im Dock sein eigenes.
            .with_icon(egui::IconData::default()),
        ..Default::default()
    };
    eframe::run_native(
        "Einbahn",
        options,
        Box::new(|cc| {
            ui::setup(&cc.egui_ctx);
            let scene = Scene::new(cc.wgpu_render_state.as_ref().ok_or("Keine Grafikausgabe")?);
            Ok(Box::new(App { engine, scene, focus: None, notice: None, remove: None, title_up: None, glass_hot: false, choose: VecDeque::new(), start: std::env::args_os().skip(1).map(Into::into).collect(), flags: ui::load_flags(&cc.egui_ctx), vpn_apps: None }))
        }),
    )
}

struct App {
    engine: Arc<Engine>,
    scene: Scene,
    /// Torrent, den die Sanduhr zeigt.
    focus: Option<[u8; 20]>,
    notice: Option<(String, Instant)>,
    remove: Option<[u8; 20]>,
    title_up: Option<bool>,
    /// Maus über der Sanduhr.
    glass_hot: bool,
    /// Torrents mit mehreren Dateien, die auf die Auswahl warten, samt abgewählten Dateien.
    choose: VecDeque<(Source, HashSet<usize>)>,
    /// Beim Start übergebene Dateien, sobald das VPN steht.
    start: Vec<PathBuf>,
    flags: egui::TextureHandle,
    /// Installierte VPN-Apps und wann zuletzt gesucht wurde.
    vpn_apps: Option<(Vec<(String, PathBuf)>, Instant)>,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let up = self.engine.tunnel().is_some();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        self.take(dropped, up);
        if up {
            let start = std::mem::take(&mut self.start);
            self.take(start, up);
        }
        if self.title_up != Some(up) {
            self.title_up = Some(up);
            let t = if up { "Einbahn – VPN verbunden" } else { "Einbahn – KEIN VPN" };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.into()));
        }
        let rows = self.engine.rows();
        let row = self.focused(&rows);
        let mood = match row.map(|r| &r.phase) {
            Some(Phase::Done) if up => Mood::Done,
            _ if !up => Mood::NoVpn,
            None => Mood::Idle,
            Some(Phase::Paused | Phase::Error(_)) => Mood::Paused,
            Some(_) => Mood::Loading(row.map_or(0, |r| r.speed)),
        };
        let part = row.map_or(1.0, |r| if r.phase == Phase::Done { 1.0 } else if r.total > 0 { r.have as f32 / r.total as f32 } else { 0.0 });
        let hover = up && (self.glass_hot || ctx.input(|i| !i.raw.hovered_files.is_empty()));
        self.scene.update(ctx.input(|i| i.stable_dt), row.map(|r| r.torrent.info_hash), part, mood, hover);
        ctx.request_repaint_after(self.scene.pause_between_frames());

        let all = ui.max_rect();
        let backdrop = ui.painter().add(egui::Shape::Noop);
        // Oben am Rand lässt sich das Fenster weiter verschieben.
        let top = Rect::from_min_size(all.min, vec2(all.width(), 28.0));
        if ui.interact(top, ui.scope_id().with("top"), Sense::drag()).drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let mut glass = None;
        let mut ring = Rect::ZERO;
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin { top: 24, ..egui::Margin::same(16) })).show(ui, |ui| {
            ring = self.vpn_status(ui);
            if let Some((n, t)) = &self.notice {
                ui.add(egui::Label::new(RichText::new(n).color(RED)).wrap());
                if t.elapsed() > Duration::from_secs(12) {
                    self.notice = None;
                }
            }
            if !self.choose.is_empty() {
                return self.chooser(ui, up);
            }
            let list = if rows.is_empty() { 0.0 } else { (rows.len().min(3) as f32 * 56.0 + if self.remove.is_some() { 40.0 } else { 0.0 }).min(208.0) };
            let h = ui.available_height() - list - 40.0;
            glass = Some(self.hourglass(ui, up, row, h));
            if !rows.is_empty() {
                egui::ScrollArea::vertical().auto_shrink(false).max_height(list).show(ui, |ui| {
                    for r in &rows {
                        self.row(ui, r, row.is_some_and(|s| Arc::ptr_eq(&s.torrent, &r.torrent)));
                    }
                });
            }
            self.footer(ui, up);
        });
        self.scene.paint_at(ui.painter(), backdrop, all, ring, glass);
    }
}

impl App {
    fn say(&mut self, r: anyhow::Result<()>) {
        self.notice = r.err().map(|e| (format!("{e:#}"), Instant::now()));
    }

    /// Nimmt Torrent-Dateien an. Eine einzelne Datei startet sofort, bei mehreren kommt erst die Auswahl.
    fn take(&mut self, paths: Vec<PathBuf>, up: bool) {
        for p in paths {
            if !up {
                return self.say(Err(anyhow::anyhow!("Verbinde zuerst das VPN, dann kannst du Torrent-Dateien laden.")));
            }
            let r = read_torrent(&p).and_then(|src| {
                anyhow::ensure!(!self.engine.has(&src) && !self.choose.iter().any(|c| c.0.info_hash == src.info_hash), "Dieser Torrent ist schon in der Liste");
                if src.meta.as_ref().is_some_and(|m| m.files.iter().filter(|f| !f.pad).count() > 1) {
                    self.choose.push_back((src, HashSet::new()));
                    return Ok(());
                }
                self.focus = Some(src.info_hash);
                self.engine.add(src, HashSet::new())
            });
            self.say(r);
        }
    }

    /// Welchen Torrent zeigt die Sanduhr? Den angeklickten, sonst den ersten, der noch lädt.
    fn focused<'a>(&mut self, rows: &'a [Row]) -> Option<&'a Row> {
        let find = |h: Option<[u8; 20]>| rows.iter().find(|r| Some(r.torrent.info_hash) == h);
        let best = find(self.focus).or_else(|| rows.iter().find(|r| !matches!(r.phase, Phase::Done | Phase::Paused))).or(rows.last());
        self.focus = best.map(|r| r.torrent.info_hash);
        best
    }

    fn pick(&mut self) {
        if let Some(files) = rfd::FileDialog::new().add_filter("Torrent", &["torrent"]).pick_files() {
            // Der Auswahldialog kann lange offen gewesen sein.
            self.take(files, self.engine.tunnel().is_some());
        }
    }

    /// Platz für die Sanduhr und darunter nur die Restzeit. Die ganze Fläche nimmt Torrent-Dateien an.
    fn hourglass(&mut self, ui: &mut egui::Ui, up: bool, row: Option<&Row>, height: f32) -> (egui::Pos2, f32) {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), if up { Sense::click() } else { Sense::hover() });
        let (head, sub) = match row.map(|r| (&r.phase, r)) {
            _ if !up => ("Zuerst VPN verbinden".to_owned(), if row.is_some() { "Dein Download wartet und läuft danach von selbst weiter." } else { "Danach kannst du hier Torrent-Dateien laden." }),
            None => ("Torrent-Datei hier ablegen".into(), "oder klicken und auswählen"),
            Some((Phase::Done, _)) => ("Fertig".into(), ""),
            Some((Phase::Paused, _)) => ("Pausiert".into(), ""),
            Some((Phase::Error(_), _)) => ("Angehalten".into(), "Unten steht der Grund."),
            Some((Phase::Checking, _)) => ("Prüfe Dateien …".into(), ""),
            Some((Phase::Downloading, r)) if r.speed > 1000 && r.peers > 0 => (format!("noch {}", duration((r.total - r.have) / self.scene.calm_speed().max(r.speed / 4).max(1))), ""),
            Some((Phase::Downloading, r)) if r.peers > 0 => ("Gleich geht es los …".into(), ""),
            Some(_) => ("Sucht Quellen …".into(), ""),
        };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, up, &head));
        self.glass_hot = up && (r.hovered() || r.has_focus());
        let tip = row.filter(|r| r.total > 0).map(|r| format!("{} von {} geladen\n{}/s, 0 B hochgeladen", human(r.have), human(r.total), human(r.speed)));
        let p = ui.painter();
        let y = rect.bottom() - if sub.is_empty() { 30.0 } else { 46.0 };
        p.text(pos2(rect.center().x, y), Align2::CENTER_CENTER, head, bold(if row.is_some() && up { 30.0 } else { 24.0 }), self.scene.accent());
        p.text(pos2(rect.center().x, y + 28.0), Align2::CENTER_CENTER, sub, font(14.0), SOFT);
        let r = match tip {
            Some(t) => r.on_hover_text(t),
            None => r,
        };
        if up && r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.pick();
        }
        let space = rect.with_max_y(y - 24.0);
        (space.center(), (space.height() / 2.0 / 1.10).min(rect.width() * 0.42))
    }

    fn chooser(&mut self, ui: &mut egui::Ui, up: bool) {
        let Some((src, skip)) = self.choose.front_mut() else { return };
        let Some(meta) = src.meta.as_ref() else { return };
        let files: Vec<usize> = (0..meta.files.len()).filter(|i| !meta.files[*i].pad).collect();
        ui.add(egui::Label::new(RichText::new(&src.name).font(bold(18.0))).truncate());
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.label(RichText::new("Welche Dateien möchtest du laden?").color(SOFT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let all = skip.is_empty();
                if ui.button(if all { "Keine" } else { "Alle" }).clicked() {
                    *skip = if all { files.iter().copied().collect() } else { HashSet::new() };
                }
            });
        });
        let list = (ui.available_height() - 62.0).max(60.0);
        egui::ScrollArea::vertical().auto_shrink(false).max_height(list).show_rows(ui, 40.0, files.len(), |ui, range| {
            for &i in &files[range] {
                let f = &meta.files[i];
                let name = f.path.strip_prefix(&meta.name).unwrap_or(&f.path).display().to_string();
                let on = !skip.contains(&i);
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name));
                let hot = r.hovered() || r.has_focus();
                let p = ui.painter().clone();
                pane(&p, rect, if hot { 30 } else { 14 });
                tick(&p, rect.left_center() + vec2(22.0, 0.0), on, hot);
                let size = p.text(rect.right_center() - vec2(14.0, 0.0), Align2::RIGHT_CENTER, human(f.len), font(13.0), SOFT);
                let area = Rect::from_min_max(pos2(rect.left() + 44.0, rect.top()), pos2(size.left() - 12.0, rect.bottom()));
                ui.scope_builder(UiBuilder::new().max_rect(area).layout(Layout::left_to_right(Align::Center)), |ui| {
                    ui.add(egui::Label::new(RichText::new(&name).color(if on { TEXT } else { DIM })).truncate().sense(Sense::empty()));
                });
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !skip.remove(&i) {
                    skip.insert(i);
                }
            }
        });
        ui.add_space(6.0);
        let bytes: u64 = files.iter().filter(|i| !skip.contains(i)).map(|i| meta.files[*i].len).sum();
        let ready = up && skip.len() < files.len();
        let (mut start, mut cancel) = (false, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::right_to_left(Align::Center), |ui| {
            let text = if up { format!("Herunterladen ({})", human(bytes)) } else { "Zuerst VPN verbinden".into() };
            let b = egui::Button::new(RichText::new(text).font(bold(15.0)).color(if ready { BG } else { SOFT })).fill(if ready { BLUE } else { RAISED }).min_size(vec2(0.0, 40.0));
            start = ui.add_enabled(ready, b).clicked();
            cancel = ui.add(egui::Button::new("Abbrechen").min_size(vec2(0.0, 40.0))).clicked();
        });
        if (start || cancel)
            && let Some((src, skip)) = self.choose.pop_front()
            && start
        {
            self.focus = Some(src.info_hash);
            let r = self.engine.add(src, skip);
            self.say(r);
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, r: &Row, shown: bool) {
        let t = &r.torrent;
        let asking = self.remove == Some(t.info_hash);
        let (rect, click) = ui.allocate_exact_size(vec2(ui.available_width(), if asking { 88.0 } else { 48.0 }), Sense::click());
        click.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, shown, &r.name));
        pane(ui.painter(), rect, if shown || click.hovered() || click.has_focus() { 26 } else { 12 });
        if click.clicked() {
            self.focus = Some(t.info_hash);
        }
        let line = |top: f32| Rect::from_min_max(pos2(rect.left() + 16.0, rect.top() + top), pos2(rect.right() - 8.0, rect.top() + top + 32.0));
        ui.scope_builder(UiBuilder::new().max_rect(line(8.0)).layout(Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icon_button(ui, Icon::Cross, "Löschen").clicked() {
                self.remove = if asking { None } else { Some(t.info_hash) };
            }
            if icon_button(ui, Icon::Folder, "Ordner öffnen").clicked() {
                open(&t.dir);
            }
            match r.phase {
                Phase::Done => {}
                Phase::Paused | Phase::Error(_) => {
                    let (i, n) = if r.phase == Phase::Paused { (Icon::Play, "Fortsetzen") } else { (Icon::Retry, "Nochmal versuchen") };
                    if icon_button(ui, i, n).clicked() {
                        self.engine.resume(t);
                        self.engine.save();
                    }
                }
                _ => {
                    if icon_button(ui, Icon::Pause, "Pause").clicked() {
                        self.engine.pause(t);
                    }
                }
            }
            let part = if r.total > 0 { r.have as f32 / r.total as f32 } else { 0.0 };
            let (state, col) = match &r.phase {
                Phase::Done => ("Fertig".to_owned(), GREEN),
                Phase::Paused => ("Pausiert".into(), SOFT),
                Phase::WaitingForVpn => ("Wartet auf VPN".into(), RED),
                Phase::Error(e) => (e.clone(), RED),
                _ => (format!("{} %", (part * 100.0).floor()), SOFT),
            };
            ui.add_space(8.0);
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width() * 0.6);
                let l = ui.add(egui::Label::new(RichText::new(&state).size(13.0).color(col)).truncate().sense(Sense::empty()));
                if matches!(r.phase, Phase::Error(_)) {
                    l.on_hover_text(state);
                }
            });
            ui.add_space(8.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(&r.name).size(14.0)).truncate().sense(Sense::empty())));
        });
        if asking {
            ui.scope_builder(UiBuilder::new().max_rect(line(48.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
                let bin = ui.button(RichText::new("Dateien in den Papierkorb").color(RED)).clicked();
                let list = ui.button("Nur aus der Liste").on_hover_text("Die Dateien bleiben im Ordner.").clicked();
                if bin {
                    let r = self.engine.trash(t);
                    self.say(r);
                } else if list {
                    self.engine.remove(t);
                }
                if bin || list || ui.button("Abbrechen").clicked() {
                    self.remove = None;
                }
            });
        }
    }

    /// Unten klein: weitere Datei wählen und Speicherort ändern.
    fn footer(&mut self, ui: &mut egui::Ui, up: bool) {
        let folder = self.engine.folder();
        let name = folder.file_name().map_or(folder.display().to_string(), |n| n.to_string_lossy().into_owned());
        let quiet = |t: String| egui::Button::new(RichText::new(t).size(12.0).color(SOFT)).frame(false).truncate();
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                if up && ui.add(quiet("+ Torrent-Datei".into())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.pick();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(quiet(format!("Speichert in: {name}"))).on_hover_text(format!("{}\nKlicken zum Ändern", folder.display())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                        && let Some(p) = rfd::FileDialog::new().set_directory(&folder).pick_folder()
                    {
                        self.engine.set_folder(p);
                    }
                });
            });
        });
    }

    /// VPN-Anzeige über der Sanduhr. Den Lichtring darum zeichnet die Szene, zurück kommt sein Platz.
    fn vpn_status(&mut self, ui: &mut egui::Ui) -> Rect {
        let tun = self.engine.tunnel();
        let exit = tun.as_ref().and_then(|_| self.engine.exit());
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::hover());
        let ring = Rect::from_center_size(rect.center(), vec2((rect.width() - 40.0).min(440.0), 98.0));
        let p = ui.painter().clone();
        let (head, col, sign) = if tun.is_some() { ("VPN VERBUNDEN", GREEN, Icon::Check) } else { ("KEIN VPN", RED, Icon::Cross) };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, head));

        let text = p.layout_no_wrap(head.into(), bold(23.0), Color32::WHITE);
        let x = ring.center().x - (text.size().x + 36.0) / 2.0;
        let y = ring.center().y - 16.0;
        p.circle_filled(pos2(x + 13.0, y), 13.0, col);
        icon(&p, pos2(x + 13.0, y), 16.0, sign, BG);
        p.galley(pos2(x + 36.0, y - text.size().y / 2.0), text, Color32::WHITE);

        let y = ring.center().y + 19.0;
        if let Some(e) = &exit {
            let land = e.country.as_deref().map(|c| (c, country(c)));
            let name = land.map_or("Land unbekannt", |(c, l)| l.map_or(c, |l| l.0));
            let ip = p.layout_no_wrap(e.ip.clone(), bold(16.0), Color32::WHITE);
            let name = p.layout_no_wrap(name.into(), font(15.0), TEXT);
            let sign = land.and_then(|l| l.1).map(|l| l.1);
            let flag_w = if sign.is_some() { 40.0 } else { 0.0 };
            let mut x = ring.center().x - (flag_w + ip.size().x + 12.0 + name.size().x) / 2.0;
            if let Some(n) = sign {
                flag(&p, &self.flags, n, Rect::from_min_size(pos2(x, y - 11.25), vec2(30.0, 22.5)));
            }
            x += flag_w;
            let next = x + ip.size().x + 12.0;
            p.galley(pos2(x, y - ip.size().y / 2.0), ip, Color32::WHITE);
            p.galley(pos2(next, y - name.size().y / 2.0), name, TEXT);
            r.on_hover_text("Diese Adresse und dieses Land sehen andere von dir.\nWird jede Minute durch das VPN neu geprüft.");
        } else if tun.is_some() {
            p.text(pos2(ring.center().x, y), Align2::CENTER_CENTER, "IP-Adresse wird geprüft …", font(15.0), TEXT);
        } else if cfg!(target_os = "macos") {
            if self.vpn_apps.as_ref().is_none_or(|(_, t)| t.elapsed() > Duration::from_secs(5)) {
                self.vpn_apps = Some((vpnapps::installed(), Instant::now()));
            }
            let apps = self.vpn_apps.as_ref().map_or(&[][..], |a| &a.0);
            let label = match apps {
                [] => "VPN einschalten".into(),
                [(name, _)] => format!("{name} öffnen"),
                _ => "VPN-App öffnen".into(),
            };
            let w = p.layout_no_wrap(label.clone(), bold(14.0), VPN_OFF).size().x + 32.0;
            let b = egui::Button::new(RichText::new(label).font(bold(14.0)).color(VPN_OFF)).fill(Color32::WHITE);
            let r = ui.put(Rect::from_center_size(pos2(ring.center().x, y + 2.0), vec2(w, 30.0)), b);
            let mut open = None;
            match apps {
                [] if r.clicked() => open = Some(PathBuf::from(vpnapps::SETTINGS)),
                [(_, path)] if r.clicked() => open = Some(path.clone()),
                [_, _, ..] => {
                    egui::Popup::menu(&r).align(egui::RectAlign::BOTTOM).show(|ui| {
                        for (name, path) in apps {
                            if ui.button(RichText::new(name).font(font(15.0))).clicked() {
                                open = Some(path.clone());
                            }
                        }
                    });
                }
                _ => {}
            }
            if let Some(what) = open
                && !std::process::Command::new("open").arg(what).status().is_ok_and(|s| s.success())
            {
                self.say(Err(anyhow::anyhow!("Das ließ sich nicht öffnen. Schalte dein VPN bitte selbst ein.")));
            }
        } else {
            p.text(pos2(ring.center().x, y), Align2::CENTER_CENTER, "Alle Downloads sind angehalten.", font(15.0), TEXT);
        }
        ring
    }
}

fn open(dir: &Path) {
    let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(dir).spawn();
}

fn duration(s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..86400 => format!("{} h {} min", s / 3600, s % 3600 / 60),
        _ => format!("{} Tage", s / 86400),
    }
}
