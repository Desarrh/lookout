#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(deprecated)]

mod agent;
mod alertes;
mod app;
mod chasse;
mod cli;
mod demo;
mod fuites;
mod docker;
mod hunter;
mod journal;
mod origine;
mod pdh;
mod qol;

mod relance;
mod sampler;
mod startup;
mod surveillance;
mod sys;
mod travail;
mod ui;
mod vue_ports;
mod winfo;

/// Tests qui lancent de vrais processus jetables : un à la fois (sinon la sieste de projet
/// endormirait les processus des autres tests, tous sous C:\Dev\vigie).
#[cfg(test)]
pub static TEST_PROCESSUS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Processus jetable des tests, **sans fenêtre de console**. L'exe de test est une appli à fenêtre
/// (`windows_subsystem`) : sans ce drapeau, Windows ouvre une console visible qui prend le focus,
/// même par-dessus un jeu (règle n° 0).
#[cfg(test)]
pub fn jetable(exe: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(exe);
    c.creation_flags(0x0800_0000);
    c
}

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// Rendu sans GPU, comme l'Explorateur : egui dessine sur le processeur, softbuffer copie l'image
/// dans la fenêtre (GDI). Pas de contexte OpenGL/DirectX ⇒ pas des ~150 Mo du pilote graphique,
/// et Vigie ne réveille jamais le GPU pendant qu'un jeu tourne.
struct Gfx {
    window: Rc<Window>,
    egui: egui_winit::State,
    _context: softbuffer::Context<Rc<Window>>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    renderer: Rc<RefCell<EguiSoftwareRender>>,
}

enum UserEvent {
    RepaintAt(Instant),
    /// une autre instance a été lancée (Ctrl+Maj+Échap, raccourci…) : ramener la fenêtre
    Front,
    /// nouvelle mesure arrivée
    Sample,
    /// l'installation d'une mise à jour a changé d'état : fenêtre réduite, aucune image ne la verrait
    Maj,
    /// Copper demande la fermeture (mise à jour) : enregistrer et quitter vraiment
    Quit,
}

struct Runner {
    ctx: egui::Context,
    gfx: Option<Gfx>,
    app: Option<app::App>,
    settings: Option<app::Settings>,
    /// réglages mal lus : à dire à l'ouverture
    lecture: Option<String>,
    next_repaint: Option<Instant>,
    /// la première image est affichée : la nouvelle version (après mise à jour) est confirmée
    confirmee: bool,
    /// Lookout a le clavier : l'utilisateur le regarde
    focus: bool,
    /// fenêtre entièrement couverte : heure du prochain coup d'œil (aucun événement ne le dit)
    guet: Option<Instant>,
    /// « Toujours devant », tel qu'il est appliqué à la fenêtre
    devant: bool,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
}

impl Runner {
    /// Rythme de mesure : normal devant, 2 s quand l'utilisateur est ailleurs, 10 s et aucune image si la
    /// fenêtre est réduite ou entièrement couverte.
    fn regime(&mut self) {
        let (Some(g), Some(app)) = (&self.gfx, self.app.as_mut()) else { return };
        let sz = g.window.inner_size();
        let reduite = sz.width == 0 || sz.height == 0 || g.window.is_minimized().unwrap_or(false);
        // fenêtre de test : jamais le focus, toujours au fond ; `VIGIE_TEST_REGIME` choisit (`discret`, `couverte`)
        let essai = std::env::var("VIGIE_TEST_REGIME").ok().filter(|_| socle::testmode::enabled());
        let (devant, couverte) = if socle::testmode::enabled() && essai.as_deref() != Some("reel") {
            (essai.is_none(), essai.as_deref() == Some("couverte"))
        } else {
            (self.focus, !self.focus && !reduite && hwnd(&g.window).is_some_and(sys::couverte))
        };
        if essai.is_some() {
            eprintln!("regime : devant {devant}, couverte {couverte}, reduite {reduite}");
        }
        self.guet = couverte.then(|| Instant::now() + Duration::from_secs(1));
        app.set_discret(!devant);
        let cachee = app.minimized;
        app.set_background(reduite || couverte);
        if cachee && !app.minimized {
            g.window.request_redraw();
        }
    }

    fn paint(&mut self) {
        let (Some(gfx), Some(app)) = (self.gfx.as_mut(), self.app.as_mut()) else { return };
        // réduite : aucune image (les mesures sont traitées sans dessiner)
        if app.minimized {
            return;
        }
        let size = gfx.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let t0 = Instant::now();
        let mut raw = gfx.egui.take_egui_input(&gfx.window);
        socle::testmode::prepare_input(&mut raw); // sans effet hors mode test
        let out = self.ctx.run_ui(raw, |ui| {
            app.debut_image(ui.ctx());
            app.tick();
            app.handle_keys(ui.ctx());
            app.draw(ui);
            app.apply_actions();
            app.garder_apparence();
        });
        if trace_images() {
            app.images += 1;
        }
        if self.devant != app.s.devant && !socle::testmode::enabled() {
            self.devant = app.s.devant;
            gfx.window.set_window_level(if self.devant { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal });
        }
        gfx.egui.handle_platform_output(&gfx.window, out.platform_output);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        if gfx.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = gfx.surface.buffer_mut() else { return };
        // fond (uni, ou image floutée et verre sous les panneaux), puis egui par-dessus
        app.hab.composer(&self.ctx, &mut buf, w.get() as usize, h.get() as usize);
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buf[..]);
            let mut target = BufferMutRef::new(px, w.get() as usize, h.get() as usize);
            gfx.renderer.borrow_mut().render(&mut target, &prims, &out.textures_delta, out.pixels_per_point);
        }
        let _ = buf.present();
        // mise à jour : la nouvelle version tourne (fin de l'essai) ; les copies (Vigie.exe) la rejoignent, hors du fil de la fenêtre
        if !self.confirmee {
            self.confirmee = true;
            if socle::update::confirm_started() {
                std::thread::spawn(|| socle::update::accorder_copies(&["Lookout.exe", "Vigie.exe"]));
            }
        }
        if app.maj.terminee() {
            let _ = self.proxy.send_event(UserEvent::Quit);
        }
        app.last_frame_ms = t0.elapsed().as_secs_f32() * 1000.0;
        if trace_images() {
            if let Some(d) = DEPART.get() {
                let s = d.elapsed().as_secs();
                if s / 10 != app.images_dix {
                    app.images_dix = s / 10;
                    eprintln!("images : {} a {} s", app.images, s);
                }
            }
        }
        // mesure du démarrage (tools/mesure.ps1) : première image avec des données, une seule fois
        if app.snap.is_some() && std::env::var_os("VIGIE_TRACE_DEMARRAGE").is_some() {
            if let Some(d) = DEPART.get() {
                eprintln!("premiere image avec donnees : {:.0} ms ; premiere mesure {:.0} ms ({})", d.elapsed().as_secs_f32() * 1000.0, app.snap.as_ref().map(|s| s.cost_ms).unwrap_or(0.0), app.snap.as_ref().map(|s| s.parts.as_str()).unwrap_or(""));
                // SAFETY : un seul thread lit cette variable, et seulement ici
                unsafe { std::env::remove_var("VIGIE_TRACE_DEMARRAGE") };
            }
        }
    }

    fn save(&mut self) {
        if let Some(app) = self.app.as_mut() {
            if let Some(g) = &self.gfx {
                let sz = g.window.inner_size().to_logical::<f32>(g.window.scale_factor());
                // réduite : ni taille ni place ne veulent dire quelque chose ; agrandie : garder celles d'avant
                if sz.width > 100.0 && !g.window.is_minimized().unwrap_or(false) {
                    app.s.agrandie = g.window.is_maximized();
                    if !app.s.agrandie {
                        app.s.window = Some((sz.width, sz.height));
                        app.s.place = g.window.outer_position().ok().map(|p| (p.x, p.y));
                    }
                }
            }
            app.s.save();
            if let Some(s) = &app.snap {
                journal::Releve::save(&s.procs);
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for Runner {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        // 1280 × 800 : le cadrage de la maquette « Chasse » (chasseur + colonne « Avant de jouer »)
        let (w, h) = self.settings.as_ref().and_then(|s| s.window).unwrap_or((1280.0, 800.0));
        let attrs = Window::default_attributes()
            .with_title("Lookout")
            .with_inner_size(LogicalSize::new(w.max(820.0), h.max(500.0)))
            .with_min_inner_size(LogicalSize::new(820.0, 500.0))
            .with_window_icon(window_icon());
        // Règle n°0 : en test (--test-hors-ecran), fenêtre hors écran, sans focus, hors barre des tâches.
        let test = socle::testmode::enabled();
        let attrs = match self.settings.as_ref().filter(|_| !test) {
            Some(s) => {
                let ecrans: Vec<(i32, i32, i32, i32)> = el.available_monitors().map(|m| (m.position().x, m.position().y, m.size().width as i32, m.size().height as i32)).collect();
                let attrs = attrs.with_maximized(s.agrandie);
                match s.place.filter(|p| place_visible(*p, w as i32, &ecrans)) {
                    Some((x, y)) => attrs.with_position(winit::dpi::PhysicalPosition::new(x, y)),
                    None => attrs,
                }
            }
            None => attrs,
        };
        // socle v0.1.2 : invisible et sans focus à la création, puis `hide` (opacité 0, au fond de la pile, à l'écran pour rester dessinée)
        let attrs = if test { attrs.with_visible(false).with_active(false) } else { attrs };
        let window = Rc::new(el.create_window(attrs).expect("création de la fenêtre"));
        if test {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = window.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    socle::testmode::hide(w.hwnd.get());
                    // mesure du mode arrière-plan : réduite sans activer (aucun changement de focus)
                    if std::env::var_os("VIGIE_TEST_REDUIT").is_some() {
                        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(w.hwnd.get() as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE) };
                    }
                }
            }
        }
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer");
        let surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
        let egui = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), None, Some(8192));
        let renderer = Rc::new(RefCell::new(EguiSoftwareRender::new(ColorFieldOrder::Bgra)));
        if self.app.is_none() {
            let s = self.settings.take().unwrap_or_default();
            let mut a = app::App::new(&self.ctx, s);
            let px = self.proxy.clone();
            let _ = a.waker.set(Box::new(move || {
                let _ = px.send_event(UserEvent::Sample);
            }));
            if let Some(msg) = socle::crash::pending_toast(app::nom(), "Lookout") {
                a.toast(msg, true);
            }
            if let Some(msg) = self.lecture.take() {
                a.toast(msg, true);
            }
            self.app = Some(a);
        }
        if let Some(app) = self.app.as_mut() {
            let px = self.proxy.clone();
            app.maj.reveiller_par(move || {
                let _ = px.send_event(UserEvent::Maj);
            });
        }
        // fond « Windows » du socle : le vrai fond d'écran à sa vraie place (sans cela, il reste étiré)
        if let Some(app) = self.app.as_mut() {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = window.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    app.hab.set_fenetre(w.hwnd.get());
                    // déplacement fluide : le fond est redessiné avant que la fenêtre ne bouge, sans refaire l'interface
                    let r = renderer.clone();
                    app.hab.suivre(move |px, w, h| {
                        if let Ok(mut r) = r.try_borrow_mut() {
                            r.blit_canvas_to_buffer(&mut BufferMutRef::new(bytemuck::cast_slice_mut(px), w, h));
                        }
                    });
                }
            }
        }
        window.request_redraw();
        self.gfx = Some(Gfx { window, egui, _context: context, surface, renderer });
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(gfx) = self.gfx.as_mut() else { return };
        let resp = gfx.egui.on_window_event(&gfx.window, &event);
        match event {
            WindowEvent::CloseRequested => {
                // des projets endormis le resteraient : le dire une fois. Un 2e « fermer » ferme.
                let visible = !gfx.window.is_minimized().unwrap_or(false);
                if let Some(app) = self.app.as_mut()
                    && visible
                    && !matches!(app.confirm, Some(app::Confirm::Quitter))
                    && !app.projets_endormis().is_empty()
                {
                    app.confirm = Some(app::Confirm::Quitter);
                    gfx.window.request_redraw();
                    return;
                }
                self.save();
                el.exit();
            }
            WindowEvent::RedrawRequested => {
                self.paint();
                if self.app.as_ref().is_some_and(|a| a.quitter) {
                    self.save();
                    el.exit();
                }
            }
            WindowEvent::Moved(_) => {
                if self.app.as_ref().is_some_and(|a| a.hab.suit_le_bureau()) {
                    gfx.window.request_redraw();
                }
            }
            WindowEvent::Focused(f) => {
                self.focus = f;
                if f && let Some(app) = self.app.as_mut() && app.s.relire() {
                    app.rows_dirty = true;
                }
                if resp.repaint {
                    gfx.window.request_redraw();
                }
                self.regime();
            }
            WindowEvent::Resized(_) => {
                gfx.window.request_redraw();
                self.regime();
            }
            _ => {
                if resp.repaint {
                    gfx.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        let t = match ev {
            UserEvent::Quit => {
                self.save();
                el.exit();
                return;
            }
            UserEvent::Maj => {
                // la nouvelle version tourne : quitter même sans dessiner (fenêtre réduite)
                if self.app.as_ref().is_some_and(|a| a.maj.terminee()) {
                    self.save();
                    el.exit();
                } else if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
                return;
            }
            UserEvent::RepaintAt(t) => t,
            UserEvent::Sample => {
                // réduite : on traite la mesure sans dessiner ; sinon une image normale
                // réduite, ou jeu / vidéo en plein écran par-dessus : mesure traitée, aucune image
                self.regime();
                if let Some(app) = self.app.as_mut() {
                    app.tick();
                    // alerte : la barre des tâches clignote (ne prend jamais le focus) ; jamais en test
                    if std::mem::take(&mut app.attention) && !socle::testmode::enabled() && !app.fullscreen && !app.game_active {
                        if let Some(g) = &self.gfx {
                            g.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
                        }
                    }
                    // jeu en plein écran : on ne dessine que si Lookout est visible sur un autre écran
                    let ailleurs = app.fullscreen && !app.minimized && self.gfx.as_ref().and_then(|g| hwnd(&g.window)).is_some_and(sys::autre_ecran);
                    app.set_ailleurs(ailleurs);
                    if app.minimized || app.fullscreen && !ailleurs {
                        return;
                    }
                }
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
                return;
            }
            UserEvent::Front => {
                if let Some(g) = &self.gfx {
                    g.window.set_minimized(false);
                    g.window.focus_window();
                    g.window.request_redraw();
                }
                return;
            }
        };
        if t <= Instant::now() {
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
        } else {
            self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.guet.is_some_and(|t| t <= Instant::now()) {
            self.regime();
        }
        if let Some(t) = self.guet {
            // couverte : aucune image à prévoir, juste le prochain coup d'œil
            el.set_control_flow(ControlFlow::WaitUntil(t));
            return;
        }
        match self.next_repaint {
            Some(t) if t <= Instant::now() => {
                self.next_repaint = None;
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.save();
    }
}

/// La barre de titre d'une fenêtre ouverte là serait-elle attrapable sur l'un des écrans ?
fn place_visible((x, y): (i32, i32), largeur: i32, ecrans: &[(i32, i32, i32, i32)]) -> bool {
    ecrans.iter().any(|&(ex, ey, l, h)| x + largeur - 120 > ex && x + 120 < ex + l && y >= ey - 12 && y + 60 < ey + h)
}

#[cfg(test)]
#[test]
fn fenetre_rouverte_sur_un_ecran_present() {
    let deux = [(0, 0, 1920, 1080), (1920, 0, 1920, 1080)];
    assert!(place_visible((100, 100), 1280, &deux) && place_visible((2500, 50), 1280, &deux) && place_visible((-8, -8), 1280, &deux));
    assert!(!place_visible((2500, 50), 1280, &deux[..1]), "deuxième écran débranché");
    assert!(!place_visible((100, 1050), 1280, &deux) && !place_visible((-1250, 0), 1280, &deux) && !place_visible((-32000, -32000), 1280, &deux));
}

fn hwnd(w: &Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(include_bytes!("../assets/icon64.png")).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

/// App sans fenêtre avec une première mesure (projets en cours connus), réglages jamais réécrits.
fn app_sans_fenetre() -> app::App {
    let ctx = egui::Context::default();
    let mut s = app::Settings::load();
    s.gpu = false;
    let mut a = app::App::new(&ctx, s);
    a.headless = true;
    let t0 = Instant::now();
    while a.snap.as_ref().is_none_or(|s| s.partiel) && t0.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(30));
        a.tick();
    }
    a
}

/// `--pause-projet <dossier>` / `--reveil-projet <dossier>` : une ligne JSON.
/// Code 0 si le dossier est un projet (même sans processus), 2 sinon.
fn commande_projet(pause: bool, dossier: &str) -> i32 {
    let racine = app::Settings::load().dev_root;
    let p = std::path::Path::new(dossier.trim());
    let projet = !dossier.trim().is_empty()
        && p.is_dir()
        && p.parent().is_some_and(|par| qol::meme_dossier(&par.to_string_lossy(), &racine));
    if !projet {
        println!("{}", serde_json::json!({"v": 1, "erreur": "dossier inconnu ou pas un projet"}));
        return 2;
    }
    let mut a = app_sans_fenetre();
    let json = if pause {
        let (n, freed) = a.endormir_projet(dossier).map_or((0, 0), |(_, n, f, _)| (n, f));
        serde_json::json!({"v": 1, "pause": n, "libere_mo": freed >> 20})
    } else {
        serde_json::json!({"v": 1, "reveille": a.reveiller_projet(dossier).map_or(0, |(_, n)| n)})
    };
    println!("{json}");
    0
}

/// `--avant-jeu` (sans fenêtre, pour le launcher) : chasse les fantômes sûrs, vide la veille (si admin),
/// passe en Performances élevées. Résumé sur la sortie standard et dans %APPDATA%\Vigie\dernier-jeu.txt.
fn headless_game(enter: bool, json: bool) -> i32 {
    let (msg, libere, reveilles) = if enter {
        let ctx = egui::Context::default();
        let saved = app::Settings::load();
        let mut s = saved.clone();
        s.interval_ms = 1500;
        s.gpu = false;
        let mut a = app::App::new(&ctx, s);
        // réglages propres à ce mode : ne pas les enregistrer
        a.s.interval_ms = saved.interval_ms;
        a.s.gpu = saved.gpu;
        a.headless = true;
        let t0 = Instant::now();
        while a.hist.cpu.0.len() < 2 && t0.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(50));
            a.tick();
        }
        a.run_game_mode();
        // sans fenêtre : on attend la fin du travail (thread) avant de répondre
        a.wait_jobs(Duration::from_secs(60));
        // point de départ du prochain appel : ce qui n'aura pas bougé d'ici là sera prouvé inactif
        if let Some(s) = &a.snap {
            journal::Releve::save(&s.procs);
        }
        (a.last_toast().unwrap_or_default(), a.game_freed, 0)
    } else {
        // léger : ni egui ni thread de mesure
        // reprend un ancien prev_power resté dans settings.json, puis termine le mode jeu
        travail::EtatJeu::migrer(app::Settings::load().prev_power);
        let (msg, _, n) = travail::finir();
        (msg, 0, n)
    };
    if json {
        println!("{}", serde_json::to_string(&cli::Jeu { message: msg.clone(), libere, reveilles }).unwrap_or_default());
    } else {
        println!("{msg}");
    }
    if let Some(d) = app::Settings::dir() {
        let _ = std::fs::write(d.join("dernier-jeu.txt"), &msg);
    }
    0
}

/// Debug : `VIGIE_CAPTURE=x.png` rend l'interface **entièrement hors écran** (aucune fenêtre, aucun focus,
/// rien à l'écran de l'utilisateur) après quelques mesures, l'enregistre puis quitte. Priorité basse.
/// Options : VIGIE_VIEW, VIGIE_SELECT, VIGIE_PALETTE, VIGIE_GAME, VIGIE_DUMP, VIGIE_SIZE=1240x780.
fn capture_offscreen(path: &str) -> i32 {
    unsafe {
        use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
    let (w, h) = std::env::var("VIGIE_SIZE")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))))
        .unwrap_or((1280, 800));
    // VIGIE_PPP=1.25 : pixels par point (la maquette est rendue à 1,25 : 1600 × 1000 px = 1280 × 800 points)
    let ppp: f32 = std::env::var("VIGIE_PPP").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let ctx = egui::Context::default();
    ctx.set_zoom_factor(ppp);
    let settings = app::Settings::load();
    init_langue(&settings.langue);
    let mut app = app::App::new(&ctx, settings);
    let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
    let mut px32: Vec<u32> = vec![0; w * h];
    let mut menu = 0;
    let mut images = 0;
    let t0 = Instant::now();
    loop {
        images += 1;
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32 / ppp, h as f32 / ppp))),
            time: Some(t0.elapsed().as_secs_f64()),
            focused: false,
            ..Default::default()
        };
        // VIGIE_SURVOL=x,y (points) : pointeur posé dans egui (aucune souris Windows), pour montrer un survol
        if let Some((x, y)) = std::env::var("VIGIE_SURVOL").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))) {
            raw.events.push(egui::Event::PointerMoved(egui::pos2(x, y)));
        }
        // VIGIE_MENU=x,y (points) : clic droit posé dans egui, pour montrer le menu d'une ligne
        if let Some((x, y)) = std::env::var("VIGIE_MENU").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))) {
            let pos = egui::pos2(x, y);
            if menu < 3 && app.snap.is_some() && !app.rows_dirty {
                raw.events.push(egui::Event::PointerMoved(pos));
                if menu > 0 {
                    raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: menu == 1, modifiers: Default::default() });
                }
                menu += 1;
            }
        }
        let out = ctx.run_ui(raw, |ui| {
            app.debut_image(ui.ctx());
            app.tick();
            app.draw(ui);
            app.apply_actions();
        });
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        app.hab.composer(&ctx, &mut px32, w, h);
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut px32);
            let mut target = BufferMutRef::new(px, w, h);
            renderer.render(&mut target, &prims, &out.textures_delta, out.pixels_per_point);
        }
        let fond_pret = app.hab.fond_actif().source.est_uni() || app.hab.calques().is_some();
        let ready = app.hist.cpu.0.len() >= 4 && !app.rows_dirty && fond_pret && images >= 8;
        if std::env::var_os("VIGIE_CAPTURE_TRACE").is_some() {
            eprintln!("{:.1} s : mesures {} lignes à refaire {} fond {}", t0.elapsed().as_secs_f32(), app.hist.cpu.0.len(), app.rows_dirty, fond_pret);
        }
        if ready || t0.elapsed() > Duration::from_secs(20) {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let px: &[[u8; 4]] = bytemuck::cast_slice(&px32);
    let rgba: Vec<u8> = px.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    let _ = image::save_buffer(path, &rgba, w as u32, h as u32, image::ColorType::Rgba8);
    if let Some(s) = &app.snap {
        let mut dump = format!("{:.1} ms : {}
", s.cost_ms, s.parts);
        if let Ok(name) = std::env::var("VIGIE_DUMP") {
            for p in s.procs.iter().filter(|p| p.name.eq_ignore_ascii_case(&name)) {
                dump += &format!(
                    "{} pid {} parent {:?} session {} window {:?} ports {:?} idle {} age {} cmd {:?}
",
                    p.name, p.key.pid, p.parent, p.session, p.window, p.ports, p.idle_secs, p.age_secs, p.cmd
                );
            }
            for g in &app.ghosts {
                dump += &format!("ghost {} {:?} {}
", g.name, g.kind, g.reason);
            }
        }
        let _ = std::fs::write(format!("{path}.txt"), dump);
    }
    0
}

/// Captures de la bande-annonce (`--features capture`) : `VIGIE_CAPTURE=x.png VIGIE_SEQ=dossier` rejoue
/// un scénario de pointeur dans le rendu **sans fenêtre** et écrit chaque image différente de la
/// précédente (`NNNN.png`) avec son horodatage (`seq.json`). Temps réel : les toasts et les mesures
/// suivent l'horloge. `VIGIE_SEQ_EVENTS="400:move 180 940;560:down;620:up"` (pixels de l'image),
/// `VIGIE_SEQ_MS` = durée. Aucune souris Windows : les événements sont posés dans egui.
#[cfg(feature = "capture")]
fn capture_sequence(dir: &str) -> i32 {
    unsafe {
        use windows_sys::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
    let (w, h) = std::env::var("VIGIE_SIZE")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))))
        .unwrap_or((1280, 800));
    let ppp: f32 = std::env::var("VIGIE_PPP").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let duree: u64 = std::env::var("VIGIE_SEQ_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(5000);
    let script: Vec<(u64, String)> = std::env::var("VIGIE_SEQ_EVENTS")
        .unwrap_or_default()
        .split(';')
        .filter_map(|e| e.trim().split_once(':').and_then(|(t, c)| Some((t.trim().parse().ok()?, c.trim().to_string()))))
        .collect();
    let _ = std::fs::create_dir_all(dir);
    let ctx = egui::Context::default();
    ctx.set_zoom_factor(ppp);
    let settings = app::Settings::load();
    init_langue(&settings.langue);
    let mut app = app::App::new(&ctx, settings);
    let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
    let mut px32: Vec<u32> = vec![0; w * h];
    let mut avant: Vec<u32> = Vec::new();
    // l'encodage PNG ne retarde pas le rendu : deux threads d'écriture
    let (tx, rx) = std::sync::mpsc::sync_channel::<(usize, Vec<u32>)>(256);
    let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
    let ecrivains: Vec<_> = (0..2)
        .map(|_| {
            let (rx, dir) = (rx.clone(), dir.to_string());
            std::thread::spawn(move || {
                loop {
                    let Ok((i, px)) = ({ rx.lock().unwrap().recv() }) else { break };
                    let px: &[[u8; 4]] = bytemuck::cast_slice(&px);
                    let rgba: Vec<u8> = px.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
                    let _ = image::save_buffer(format!("{dir}/{i:04}.png"), &rgba, w as u32, h as u32, image::ColorType::Rgba8);
                }
            })
        })
        .collect();
    let depart = Instant::now();
    let mut t0: Option<Instant> = None;
    let (mut suivant, mut images, mut faits, mut pire) = (0usize, Vec::new(), Vec::new(), 0u128);
    // temps passé par étape (ms cumulées) : interface, maillage, fond, rendu, comparaison et copie
    let (mut etapes, mut n_images) = ([0f64; 5], 0u32);
    let mut pos = egui::pos2(-100.0, -100.0);
    loop {
        let debut = Instant::now();
        let t = t0.map(|t| t.elapsed().as_millis() as u64);
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32 / ppp, h as f32 / ppp))),
            time: Some(depart.elapsed().as_secs_f64()),
            focused: true,
            ..Default::default()
        };
        // un événement par image au plus (appui et relâchement jamais dans la même image)
        if let (Some(t), Some((quand, quoi))) = (t, script.get(suivant)) {
            if *quand <= t {
                suivant += 1;
                let mut m = quoi.split_whitespace();
                let bouton = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                match m.next() {
                    Some("move") => {
                        let x: f32 = m.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                        let y: f32 = m.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                        pos = egui::pos2(x / ppp, y / ppp);
                        raw.events.push(egui::Event::PointerMoved(pos));
                        faits.push(serde_json::json!({"t": t, "type": "move", "to": [x, y]}));
                    }
                    Some("down") => {
                        raw.events.push(bouton(true));
                        faits.push(serde_json::json!({"t": t, "type": "click", "at": [pos.x * ppp, pos.y * ppp]}));
                    }
                    Some("up") => raw.events.push(bouton(false)),
                    _ => {}
                }
            }
        }
        let out = ctx.run_ui(raw, |ui| {
            app.debut_image(ui.ctx());
            app.tick();
            app.draw(ui);
            app.apply_actions();
        });
        let e1 = debut.elapsed().as_secs_f64();
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let e2 = debut.elapsed().as_secs_f64();
        app.hab.composer(&ctx, &mut px32, w, h);
        let e3 = debut.elapsed().as_secs_f64();
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut px32);
            let mut target = BufferMutRef::new(px, w, h);
            renderer.render(&mut target, &prims, &out.textures_delta, out.pixels_per_point);
        }
        let e4 = debut.elapsed().as_secs_f64();
        match t {
            None => {
                let fond_pret = app.hab.fond_actif().source.est_uni() || app.hab.calques().is_some();
                if (app.hist.cpu.0.len() >= 112 && !app.rows_dirty && fond_pret) || depart.elapsed() > Duration::from_secs(20) {
                    t0 = Some(Instant::now());
                }
            }
            Some(t) => {
                pire = pire.max(debut.elapsed().as_millis());
                if px32 != avant {
                    avant.clone_from(&px32);
                    let _ = tx.send((images.len(), px32.clone()));
                    images.push(serde_json::json!({"t": if images.is_empty() { 0 } else { t }, "f": format!("{:04}.png", images.len())}));
                }
                let e5 = debut.elapsed().as_secs_f64();
                for (s, d) in etapes.iter_mut().zip([e1, e2 - e1, e3 - e2, e4 - e3, e5 - e4]) {
                    *s += d * 1000.0;
                }
                n_images += 1;
                if t > duree {
                    break;
                }
            }
        }
        // pas de cadence fixe : l'image suivante part aussitôt (≤ 34 ms entre deux images animées)
        std::thread::sleep(Duration::from_millis(if t.is_some() { 1 } else { 30 }));
    }
    drop(tx);
    for e in ecrivains {
        let _ = e.join();
    }
    let toast = app.last_toast();
    let j = serde_json::json!({"size": [w, h], "ppp": ppp, "frames": images, "events": faits, "pire_image_ms": pire as u64, "toast": toast, "ms_par_image": etapes.map(|s| (s / n_images.max(1) as f64 * 10.0).round() / 10.0)});
    let _ = std::fs::write(format!("{dir}/seq.json"), serde_json::to_string_pretty(&j).unwrap_or_default());
    0
}

/// Langue de l'interface. Jamais appelé par les commandes (`--avant-jeu`, `--etat-dev`…) :
/// leur sortie reste en français, les autres applis la lisent.
fn init_langue(choix: &str) {
    socle::i18n::init(&[("en", include_str!("../lang/en.txt"))], choix);
}

/// Vraie mise à jour, dans un dossier isolé (à lancer à la main, après la publication d'une release :
/// `LOOKOUT_ESSAI_ATTENDU=<sha256 de Lookout.exe publié> cargo test --release essai_mise_a_jour -- --ignored --nocapture`).
/// L'exe de test, copié sous le nom de l'appli, se remplace par la release publiée ; le résultat est
/// ensuite lancé sans fenêtre visible, avec des réglages et un APPDATA jetables.
#[cfg(test)]
#[test]
#[ignore]
fn essai_mise_a_jour() {
    let sha = |p: &std::path::Path| {
        let o = jetable("certutil").arg("-hashfile").arg(p).arg("SHA256").output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().nth(1).unwrap_or("").replace(' ', "").to_lowercase()
    };
    let attendu = std::env::var("LOOKOUT_ESSAI_ATTENDU").unwrap_or_default().to_lowercase();
    // on part de chacun des deux noms : l'autre doit finir identique
    for (nom, autre) in [("Lookout.exe", "Vigie.exe"), ("Vigie.exe", "Lookout.exe")] {
        let dir = std::env::temp_dir().join(format!("lookout-essai-maj-{}", nom.trim_end_matches(".exe")));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("appdata")).unwrap();
        let me = std::env::current_exe().unwrap();
        for n in [nom, autre] {
            std::fs::copy(&me, dir.join(n)).unwrap();
        }
        // 1. l'exe de test se met à jour tout seul
        let st = jetable(dir.join(nom)).args(["essai_mise_a_jour_interne", "--ignored", "--exact", "--nocapture"]).env("LOOKOUT_ESSAI", "interne").status().unwrap();
        assert!(st.success(), "mise à jour interne échouée ({nom})");
        let nouveau = sha(&dir.join(nom));
        eprintln!("{nom} après mise à jour : {nouveau}");
        if !attendu.is_empty() {
            assert_eq!(nouveau, attendu, "l'exe obtenu n'est pas celui de la release ({nom})");
        }
        // 2. la nouvelle version tourne, sans fenêtre visible ni donnée de l'utilisateur
        let mut enfant = jetable(dir.join(nom)).arg("--apres-maj").env("SOCLE_TEST", "1").env("APPDATA", dir.join("appdata")).env("LOCALAPPDATA", dir.join("appdata")).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(12));
        assert!(enfant.try_wait().unwrap().is_none(), "la nouvelle version s'est arrêtée ({nom})");
        let essai = dir.join(format!("{nom}.essai"));
        assert!(!essai.exists(), "le témoin d'essai devrait avoir disparu ({nom})");
        let copie = sha(&dir.join(autre));
        let _ = enfant.kill();
        let _ = enfant.wait();
        assert_eq!(copie, nouveau, "{autre} devrait être une copie exacte de {nom}");
        eprintln!("OK {nom} -> {autre} identiques : {copie}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn essai_mise_a_jour_interne() {
    if std::env::var_os("LOOKOUT_ESSAI").is_none() {
        return;
    }
    let u = socle::update::Updater { current: "0.0.1", ..app::UPDATER };
    let r = u.check().expect("recherche").expect("une release plus récente que 0.0.1");
    eprintln!("installation de {}", r.tag);
    u.install(&r, &|_| {}).expect("installation");
}

#[cfg(test)]
#[test]
fn anglais_complet() {
    let en = include_str!("../lang/en.txt");
    socle::i18n::check(en).unwrap();
    let manque = socle::i18n::missing(std::path::Path::new("src"), en);
    assert!(manque.is_empty(), "textes sans anglais : {manque:#?}");
}

/// `VIGIE_TRACE_IMAGES=1` : compte les images dessinées (écrit sur stderr toutes les 10 s), pour
/// vérifier qu'au repos l'interface ne dessine qu'une image par mesure.
fn trace_images() -> bool {
    static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var_os("VIGIE_TRACE_IMAGES").is_some())
}

/// Instant du lancement (mesure « fenêtre utilisable en moins de 300 ms », DIRECTION.md).
static DEPART: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn main() {
    DEPART.get_or_init(Instant::now);
    let args: Vec<String> = socle::update::arguments();
    // pour assistants IA et scripts : lecture seule, avant toute lecture ou migration des réglages
    if let Some(code) = agent::commande(&args) {
        std::process::exit(code);
    }
    // copie de Program Files ouverte par Ctrl+Maj+Échap : elle passe la main au vrai Lookout, sans droits admin
    if !args.iter().any(|a| a.starts_with("--")) && sys::passerelle() {
        return;
    }
    // ancien nom « Vigie » : réglages et journal déplacés vers « Lookout » avant toute lecture
    const CLI: &[&str] = &["--pause-projet", "--reveil-projet", "--etat-projets", "--set-taskmgr", startup::OPTION, "--avant-jeu", "--apres-jeu", "--etat-dev", "--memoire-jeu", "--memoire-jeu-dossier", "--couper-dev"];
    let cli = args.iter().any(|a| CLI.contains(&a.as_str()));
    let nom = *app::NOM.get_or_init(|| app::resoudre_nom(cli));
    socle::crash::install(nom, env!("CARGO_PKG_VERSION"));
    if let Some(i) = args.iter().position(|a| a == "--set-taskmgr") {
        let on = args.get(i + 1).map(|v| v == "on").unwrap_or(false);
        // sans les droits, demande l'autorisation (issue de secours du README)
        std::process::exit(match sys::set_taskmgr(on) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
    }
    if args.iter().any(|a| a == startup::OPTION) {
        std::process::exit(startup::executer(&args));
    }
    let json = args.iter().any(|a| a == "--json");
    // pour Launcher : mettre un projet en pause / le réveiller sans ouvrir la fenêtre
    for (opt, pause) in [("--pause-projet", true), ("--reveil-projet", false)] {
        if let Some(i) = args.iter().position(|a| a == opt) {
            std::process::exit(commande_projet(pause, args.get(i + 1).map(String::as_str).unwrap_or("")));
        }
    }
    if args.iter().any(|a| a == "--etat-projets") {
        let a = app_sans_fenetre();
        let projets: Vec<_> = a.projects.iter().map(|p| serde_json::json!({"dossier": p.dir, "en_pause": p.asleep()})).collect();
        println!("{}", serde_json::json!({"v": 1, "projets": projets}));
        std::process::exit(0);
    }
    if args.iter().any(|a| a == "--avant-jeu") {
        std::process::exit(headless_game(true, json));
    }
    if args.iter().any(|a| a == "--apres-jeu") {
        std::process::exit(headless_game(false, json));
    }
    // Pour Ultimate (garde-fou dev avant de jouer) : toujours en JSON
    if args.iter().any(|a| a == "--etat-dev") {
        println!("{}", serde_json::to_string(&cli::etat()).unwrap_or_default());
        std::process::exit(0);
    }
    // V3, pour Ultimate : pic de RAM connu d'un jeu et ce qu'il manque maintenant (JSON, ~1 ms)
    if let Some(i) = args.iter().position(|a| a == "--memoire-jeu") {
        let jeu = args.get(i + 1).cloned().unwrap_or_default();
        let s = app::Settings::load();
        let m = sys::memory();
        let avail = m.avail;
        // nom ou chemin d'exe, ou dossier d'installation (plus gros pic connu sous ce dossier)
        let v = match qol::find_game(&s.game_peaks, &jeu) {
            Some((exe, g)) => serde_json::json!({"v": 1, "connu": true, "nom": g.name, "exe": exe, "chemin": g.path, "pic_mo": g.peak >> 20, "disponible_mo": avail >> 20, "manque_mo": qol::missing(g.peak, avail) >> 20}),
            None => serde_json::json!({"v": 1, "connu": false, "disponible_mo": avail >> 20}),
        };
        println!("{v}");
        std::process::exit(0);
    }
    if args.iter().any(|a| a == "--couper-dev") {
        let (srv, dk, wsl) = (args.iter().any(|a| a == "--serveurs"), args.iter().any(|a| a == "--docker"), args.iter().any(|a| a == "--wsl"));
        let all = !(srv || dk || wsl);
        // --seulement cle1,cle2 : ne couper que ce qu'Ultimate a montré (clés `cle` de --etat-dev)
        let seulement: Option<std::collections::HashSet<String>> =
            args.iter().position(|a| a == "--seulement").and_then(|i| args.get(i + 1)).map(|l| l.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect());
        let c = cli::couper(all || srv, all || dk, all || wsl, seulement.as_ref());
        if json {
            println!("{}", serde_json::to_string(&c).unwrap_or_default());
        } else {
            println!("{}", c.resume());
        }
        std::process::exit(if c.erreurs.is_empty() { 0 } else { 2 });
    }
    // relancée en admin : l'instance non élevée est en train de se fermer
    let after_elevate = args.iter().any(|a| a == "--after-elevate");
    if let Ok(path) = std::env::var("VIGIE_CAPTURE") {
        #[cfg(feature = "capture")]
        if let Ok(dir) = std::env::var("VIGIE_SEQ") {
            std::process::exit(capture_sequence(&dir));
        }
        std::process::exit(capture_offscreen(&path));
    }
    // mise à jour : retour arrière en cas de plantage de la nouvelle version, essai, nettoyage
    socle::update::rollback_on_panic();
    if socle::update::startup() == socle::update::Startup::RolledBack {
        return;
    }
    socle::update::cleanup_old();
    // Instance unique (socle : mutex + tube nommé) : une 2e instance ramène la fenêtre.
    // Pas en test (règle n°0).
    let mut instance = None;
    if socle::testmode::enabled() {
        socle::testmode::low_priority();
    } else {
        // juste après une élévation, l'instance d'avant se ferme : lui laisser le temps, puis prendre sa place
        let t0 = Instant::now();
        while after_elevate && socle::instance::tourne(nom) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        // une fenêtre Lookout ouverte en admin ne peut pas recevoir le message d'une instance normale :
        // la ramener devant plutôt qu'en ouvrir une seconde, qui écraserait ses réglages
        if !sys::is_elevated() && !args.iter().any(|a| a.starts_with("--")) && sys::ramener_admin() {
            return;
        }
        match socle::instance::start(nom, &args) {
            socle::instance::Start::Forwarded => return,
            socle::instance::Start::Primary(i) => instance = Some(i),
            socle::instance::Start::Alone => {}
        }
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("boucle d’événements");
    let proxy = event_loop.create_proxy();
    let proxy_app = proxy.clone();
    if let Some(i) = instance {
        let p = proxy.clone();
        i.listen(move |_args| {
            let _ = p.send_event(UserEvent::Front);
        });
    }
    let (settings, lecture) = app::Settings::lire();
    init_langue(&settings.langue);
    // Copper : « Tout mettre à jour » demande la fermeture ; on enregistre et on quitte, sans question
    {
        let p = proxy_app.clone();
        socle::copper::ecouter(move || {
            let _ = p.send_event(UserEvent::Quit);
        });
    }
    let ctx = egui::Context::default();
    ctx.set_request_repaint_callback(move |info| {
        let _ = proxy.send_event(UserEvent::RepaintAt(Instant::now() + info.delay));
    });
    let mut runner = Runner { ctx, gfx: None, app: None, settings: Some(settings), lecture, next_repaint: None, confirmee: false, focus: true, guet: None, devant: false, proxy: proxy_app };
    let _ = event_loop.run_app(&mut runner);
}
