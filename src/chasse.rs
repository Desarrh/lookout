//! Vue Chasseur et colonne « Avant de jouer », dessinées comme la maquette « Chasse »
//! (`socle/examples/maquettes_vigie.rs`, mêmes nombres, en points) : la réponse d'abord
//! (« X Go récupérables »), la mémoire physique à l'échelle, les coupables groupés avec leur
//! raison, le nettoyage, puis le mode jeu et le journal de la semaine. Deux surfaces de verre,
//! le reste en aplats et filets. Tous les chiffres viennent des mesures de Vigie.
use crate::app::{Action, App, human_bytes};
use crate::hunter::{Fix, Ghost, Kind};
use crate::sampler::Key;
use egui::{Align2, Color32, CornerRadius, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use socle::icons::{self, Icon};
use socle::theme::{self, Habillage, Palette, anim};
use socle::tr;

/// Largeur de la colonne « Avant de jouer » et écart avec le panneau principal (maquette).
pub const COL_JEU: f32 = 392.0;
pub const ECART: f32 = 16.0;

const GO: f64 = 1024.0 * 1024.0 * 1024.0;
const MO: f64 = 1024.0 * 1024.0;

pub fn f(t: f32) -> FontId {
    FontId::proportional(t)
}
pub fn fb(t: f32) -> FontId {
    FontId::new(t, theme::bold())
}
fn fd(t: f32) -> FontId {
    FontId::new(t, theme::display())
}
fn mono(t: f32) -> FontId {
    FontId::monospace(t)
}
/// Facteur des rayons : coins choisis dans Apparence / 10 (rayon de l'identité VIGIE), mis à jour
/// à chaque image ; 1 sans personnalisation.
pub static COINS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

pub fn cr(r: f32) -> CornerRadius {
    let k = f32::from_bits(COINS.load(std::sync::atomic::Ordering::Relaxed));
    CornerRadius::same((r * k).round().clamp(0.0, 255.0) as u8)
}
pub fn hl(ui: &Ui, x0: f32, x1: f32, y: f32, c: Color32) {
    ui.painter().hline(x0..=x1, y, Stroke::new(1.0, c));
}
fn vl(ui: &Ui, x: f32, y0: f32, y1: f32, c: Color32) {
    ui.painter().vline(x, y0..=y1, Stroke::new(1.0, c));
}
pub fn texte(ui: &Ui, pos: egui::Pos2, al: Align2, s: &str, font: FontId, c: Color32) -> Rect {
    ui.painter().text(pos, al, s, font, c)
}
pub fn icone(ui: &Ui, c: egui::Pos2, taille: f32, ic: Icon, col: Color32) {
    icons::paint(ui.painter(), Rect::from_center_size(c, vec2(taille, taille)), ic, col);
}

/// Panneau de verre (zone déclarée au socle + liseré clair) ; sur fond uni, une surface pleine.
pub fn verre(ui: &Ui, hab: &Habillage, r: Rect, rayon: f32) {
    hab.marquer(ui.ctx(), r, rayon);
    // le rayon est déjà celui du thème (le verre du socle a le même) : pas de facteur de plus
    let cr = |r: f32| CornerRadius::same(r.round().clamp(0.0, 255.0) as u8);
    if !hab.avec_image() {
        ui.painter().rect_filled(r, cr(rayon), hab.palette_base().surface);
    }
    let reflet = if hab.sombre() { Color32::WHITE.gamma_multiply(0.14) } else { Color32::WHITE.gamma_multiply(0.75) };
    let c = if hab.avec_image() { reflet } else { hab.palette().border };
    ui.painter().rect_stroke(r, cr(rayon), Stroke::new(1.0, c), StrokeKind::Inside);
}

fn fr() -> bool {
    socle::i18n::current() == "fr"
}
fn virgule(s: String) -> String {
    if fr() { s.replace('.', ",") } else { s }
}
/// « 6,8 » (Go, une décimale).
fn go1(b: u64) -> String {
    virgule(format!("{:.1}", b as f64 / GO))
}
fn u_go() -> &'static str {
    if fr() { "Go" } else { "GB" }
}
/// « 6,8 Go », ou « 846 Mo » sous 1 Go.
fn go(b: u64) -> String {
    if (b as f64) < GO { mo(b) } else { format!("{} {}", go1(b), u_go()) }
}
/// « 846 Mo », « 1 184 Mo » (« 1,184 MB » en anglais).
pub fn mo(b: u64) -> String {
    let v = (b as f64 / MO).round() as u64;
    let n = if v >= 1000 { format!("{}{}{:03}", v / 1000, if fr() { "\u{202F}" } else { "," }, v % 1000) } else { v.to_string() };
    format!("{n} {}", if fr() { "Mo" } else { "MB" })
}

fn case(ui: &Ui, c: egui::Pos2, on: bool, p: &Palette) {
    let r = Rect::from_center_size(c, vec2(15.0, 15.0));
    if on {
        ui.painter().rect_filled(r, cr(3.0), p.accent);
        icone(ui, c, 12.0, Icon::Check, p.on_accent);
    } else {
        ui.painter().rect_stroke(r, cr(3.0), Stroke::new(1.2, p.muted), StrokeKind::Inside);
    }
}

// ---------------------------------------------------------------------------------------------
// Dates locales (journal, dernier jeu vu)
// ---------------------------------------------------------------------------------------------

/// Décalage de l'heure locale (secondes), lu une fois.
fn decalage() -> i64 {
    static D: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *D.get_or_init(|| {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
        let t = crate::journal::now() as i64;
        let ft = (t + 11_644_473_600) * 10_000_000;
        let u = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut l = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        if unsafe { FileTimeToLocalFileTime(&u, &mut l) } == 0 {
            return 0;
        }
        let lt = ((l.dwHighDateTime as i64) << 32 | l.dwLowDateTime as i64) / 10_000_000 - 11_644_473_600;
        lt - t
    })
}

/// Numéro du jour local (jours depuis le 1er janvier 1970).
fn jour(t: u64) -> i64 {
    (t as i64 + decalage()).div_euclid(86_400)
}

fn nom_jour(j: i64) -> &'static str {
    // le 1er janvier 1970 était un jeudi
    match (j + 3).rem_euclid(7) {
        0 => tr!("lun"),
        1 => tr!("mar"),
        2 => tr!("mer"),
        3 => tr!("jeu"),
        4 => tr!("ven"),
        5 => tr!("sam"),
        _ => tr!("dim"),
    }
}

/// « 6 déc. » (« Dec 6 »).
fn date_courte(t: u64) -> String {
    // jours → date civile (algorithme de H. Hinnant)
    let z = jour(t) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let fr_m = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    let en_m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let i = (m - 1).clamp(0, 11) as usize;
    if fr() { format!("{d} {}", fr_m[i]) } else { format!("{} {d}", en_m[i]) }
}

/// Boutique d'un jeu, d'après son dossier d'installation.
fn boutique(path: &str) -> Option<&'static str> {
    let l = path.to_ascii_lowercase();
    [("steamapps", "Steam"), ("epic games", "Epic"), ("gog galaxy", "GOG"), ("riot games", "Riot"), ("ea games", "EA"), ("ubisoft", "Ubisoft"), ("xboxgames", "Xbox"), ("windowsapps", "Xbox"), ("battle.net", "Battle.net")]
        .iter()
        .find(|(k, _)| l.contains(k))
        .map(|(_, v)| *v)
}

impl App {
    /// RAM des fantômes cochés (et leurs clés).
    fn coches(&self) -> (Vec<Key>, u64) {
        let sel: Vec<&Ghost> = self.ghosts.iter().filter(|g| self.coche(g)).collect();
        (sel.iter().map(|g| g.key).collect(), sel.iter().map(|g| g.ram).sum())
    }

    /// Plan d'alimentation actif, relu au plus toutes les 30 s (pas à chaque image).
    pub fn plan(&mut self) -> Option<(String, bool)> {
        if self.power.as_ref().is_none_or(|(t, _, _)| t.elapsed().as_secs() >= 30) {
            let (l, m) = crate::sys::active_power_info().map(|(_, l, m)| (l, m)).unwrap_or_default();
            self.power = Some((std::time::Instant::now(), l, m));
        }
        self.power.as_ref().map(|(_, l, m)| (l.clone(), *m)).filter(|(l, _)| !l.is_empty())
    }

    // =========================================================================================
    // Panneau principal : chasseur
    // =========================================================================================

    /// `m` : le panneau de verre entier (les onglets sont déjà dessinés en haut).
    pub fn draw_hunter(&mut self, ui: &mut Ui, m: Rect) {
        let p = self.pal;
        // positions verticales × taille du texte (1 sans personnalisation)
        let k = self.k();
        let (x0, x1) = (m.left() + 24.0, m.right() - 24.0);
        let mut acts: Vec<Action> = Vec::new();
        let total: u64 = self.ghosts.iter().map(|g| g.ram).sum();
        let (sel, sel_ram) = self.coches();

        // --- la réponse : combien, et ce qui reste à décider ---
        let gy = m.top() + 92.0 * k;
        let r = texte(ui, pos2(x0, gy), Align2::LEFT_CENTER, &go(total), fd(42.0), p.text);
        if self.ghosts.is_empty() {
            texte(ui, pos2(r.right() + 18.0, gy), Align2::LEFT_CENTER, tr!("rien à récupérer"), f(16.0), p.muted);
        } else {
            texte(ui, pos2(r.right() + 18.0, gy - 10.0), Align2::LEFT_CENTER, tr!("récupérables"), f(16.0), p.text);
            let sur: u64 = self.ghosts.iter().filter(|g| g.safe).map(|g| g.ram).sum();
            let mut a_decider: Vec<String> = Vec::new();
            for g in self.ghosts.iter().filter(|g| !g.safe) {
                let n = match g.kind {
                    Kind::Wsl => "WSL".to_string(),
                    Kind::Docker => "Docker".to_string(),
                    _ => g.name.trim_end_matches(".exe").to_string(),
                };
                if !a_decider.contains(&n) {
                    a_decider.push(n);
                }
            }
            let mut parts = Vec::new();
            if sur > 0 {
                parts.push(tr!("{s} sûrs", s = go(sur)));
            }
            if !a_decider.is_empty() {
                let liste = if a_decider.len() > 3 { format!("{}…", a_decider[..3].join(", ")) } else { a_decider.join(", ") };
                parts.push(tr!("à décider : {x}", x = liste));
            }
            let sub = parts.join(" · ");
            let sr = texte(ui, pos2(r.right() + 18.0, gy + 13.0 * k), Align2::LEFT_CENTER, &sub, f(12.5), p.muted);
            ui.interact(sr, ui.id().with("regles"), Sense::hover()).on_hover_text(tr!("Sûr : orphelin ou démon inactif, qui se relance seul"));
        }

        // --- mémoire physique, à l'échelle ---
        let by = m.top() + 146.0 * k;
        let mut ly = by + 12.0 * k + 22.0 + 34.0;
        if let Some(snap) = self.snap.clone() {
            let t = &snap.totals;
            let tot = t.mem_total.max(1);
            let apps_brut: u64 = snap.procs.iter().filter(|x| x.session == self.session && x.key.pid > 4).map(|x| x.mem).sum();
            let fant = total.min(t.mem_used);
            let apps = apps_brut.saturating_sub(fant).min(t.mem_used - fant);
            let windows = t.mem_used.saturating_sub(apps + fant);
            let dispo = tot.saturating_sub(t.mem_used);
            texte(ui, pos2(x0, by), Align2::LEFT_CENTER, &tr!("Mémoire physique").to_uppercase(), fb(10.5), p.muted);
            let droite = format!("{} / {} {}", go1(t.mem_used), go1(tot), u_go());
            texte(ui, pos2(x1, by), Align2::RIGHT_CENTER, &droite, f(11.5), p.muted);
            let bar = Rect::from_min_max(pos2(x0, by + 12.0 * k), pos2(x1, by + 34.0 * k));
            let mut segs: Vec<(&str, u64, Color32)> = vec![(tr!("Tes apps"), apps, p.text.gamma_multiply(0.62)), (tr!("Windows"), windows, p.text.gamma_multiply(0.36)), (tr!("Fantômes"), fant, p.accent)];
            match t.standby {
                Some(sb) => {
                    segs.push((tr!("Cache"), sb.min(dispo), p.text.gamma_multiply(0.14)));
                    segs.push((tr!("Libre"), dispo.saturating_sub(sb), Color32::TRANSPARENT));
                }
                None => segs.push((tr!("Disponible"), dispo, Color32::TRANSPARENT)),
            }
            let mut bx = bar.left();
            for (_, v, c) in &segs {
                let w = bar.width() * *v as f32 / tot as f32;
                ui.painter().rect_filled(Rect::from_min_max(pos2(bx, bar.top()), pos2(bx + w, bar.bottom())), cr(0.0), *c);
                bx += w;
            }
            ui.painter().rect_stroke(bar, cr(0.0), Stroke::new(1.0, p.border), StrokeKind::Outside);
            // graduations : tous les 8 Go (4 ou 2 sur une petite machine), la dernière écrite en entier
            let tot_go = tot as f64 / GO;
            let pas = if tot_go > 32.0 { 8.0 } else if tot_go > 12.0 { 4.0 } else { 2.0 };
            let fin = texte(ui, pos2(bar.right(), bar.bottom() + 7.0 * k), Align2::RIGHT_TOP, &format!("{} {}", go1(tot), u_go()), f(10.0), p.muted);
            let mut g = 0.0;
            while g < tot_go {
                let tx = bar.left() + bar.width() * (g / tot_go) as f32;
                vl(ui, tx, bar.bottom() + 1.0 * k, bar.bottom() + 5.0 * k, p.muted);
                if tx + 12.0 < fin.left() {
                    texte(ui, pos2(tx, bar.bottom() + 7.0 * k), if g == 0.0 { Align2::LEFT_TOP } else { Align2::CENTER_TOP }, &format!("{g:.0}"), f(10.0), p.muted);
                }
                g += pas;
            }
            vl(ui, bar.right(), bar.bottom() + 1.0 * k, bar.bottom() + 5.0 * k, p.muted);
            let mut lx = x0;
            ly = bar.bottom() + 34.0 * k;
            for (t, v, c) in &segs {
                // ne tient plus sur la ligne (texte agrandi) : à la ligne
                let val = format!("{} {}", go1(*v), u_go());
                let large = 22.0 + galley(ui, t, f(12.0), p.text).size().x + galley(ui, &val, fb(12.0), p.text).size().x;
                if lx > x0 && lx + large > x1 {
                    lx = x0;
                    ly += 20.0 * k;
                }
                let sq = Rect::from_min_size(pos2(lx, ly - 5.0), vec2(10.0, 10.0));
                ui.painter().rect_filled(sq, cr(2.0), *c);
                ui.painter().rect_stroke(sq, cr(2.0), Stroke::new(1.0, p.border), StrokeKind::Inside);
                let a = texte(ui, pos2(lx + 16.0, ly), Align2::LEFT_CENTER, t, f(12.0), p.text);
                let b = texte(ui, pos2(a.right() + 6.0, ly), Align2::LEFT_CENTER, &val, fb(12.0), p.text);
                lx = b.right() + 22.0;
            }
        }
        let y = ly + 22.0 * k;
        hl(ui, m.left(), m.right(), y, p.border);

        // --- coupables groupés (défilent entre la barre de mémoire et la barre d'action) ---
        let ay = m.bottom() - 52.0 * k;
        let liste = Rect::from_min_max(pos2(m.left(), y + 1.0 * k), pos2(m.right(), ay - 1.0));
        let mut lu = ui.new_child(egui::UiBuilder::new().max_rect(liste));
        lu.set_clip_rect(liste.intersect(ui.clip_rect()));
        let groupes: Vec<(Kind, Vec<Ghost>)> = Kind::ORDER.iter().map(|k| (*k, self.ghosts.iter().filter(|g| g.kind == *k).cloned().collect::<Vec<_>>())).filter(|(_, v)| !v.is_empty()).collect();
        let hauteur: f32 = 3.0 + groupes.iter().enumerate().map(|(i, (_, v))| if i > 0 { 6.0 * k } else { 0.0 } + 26.0 * k + 42.0 * k * v.len() as f32).sum::<f32>() + 8.0;
        egui::ScrollArea::vertical().id_salt("chasse").auto_shrink([false, false]).show(&mut lu, |ui| {
            let (zone, _) = ui.allocate_exact_size(vec2(liste.width(), hauteur), Sense::hover());
            let mut y = zone.top() + 3.0;
            let mut basculer: Option<(Key, bool)> = None;
            for (gi, (kind, items)) in groupes.iter().enumerate() {
                if gi > 0 {
                    y += 6.0 * k;
                }
                let somme: u64 = items.iter().map(|g| g.ram).sum();
                texte(ui, pos2(x0, y + 14.0 * k), Align2::LEFT_CENTER, &kind.label().to_uppercase(), fb(10.5), p.muted);
                texte(ui, pos2(x1 - 112.0 * k, y + 14.0 * k), Align2::RIGHT_CENTER, &mo(somme), f(11.0), p.muted);
                y += 26.0 * k;
                for g in items {
                    let rr = Rect::from_min_max(pos2(m.left() + 8.0, y), pos2(m.right() - 8.0, y + 42.0 * k));
                    if ui.is_rect_visible(rr) {
                        let on = self.coche(g);
                        let resp = ui.interact(rr, ui.id().with(("fantome", g.key)), Sense::click());
                        let survol = ui.rect_contains_pointer(rr) && ui.clip_rect().contains(rr.center());
                        anim::fond(ui, rr, &resp, false, p.hover_bg, p.sel_bg, cr(6.0));
                        if survol && !resp.hovered() {
                            ui.painter().rect_filled(rr, cr(6.0), p.hover_bg);
                        }
                        case(ui, pos2(x0 + 7.0, y + 15.0 * k), on, &p);
                        let nom = if g.count > 1 { format!("{} ×{}", g.name, g.count) } else { g.name.clone() };
                        let gn = socle::ui::trunc(ui, &nom, fb(13.0), p.text, x1 - 140.0 * k - (x0 + 28.0));
                        ui.painter().galley(pos2(x0 + 28.0, y + 15.0 * k - gn.size().y / 2.0), gn, p.text);
                        let revenu = self.revenu(g.key);
                        let raison = revenu.as_ref().map(|(x, _)| tr!("Revenu · {x}", x = x));
                        let gr = socle::ui::trunc(ui, raison.as_ref().unwrap_or(&g.reason), f(11.5), p.muted, x1 - 140.0 * k - (x0 + 28.0));
                        ui.painter().galley(pos2(x0 + 28.0, y + 30.0 * k - gr.size().y / 2.0), gr, p.muted);
                        texte(ui, pos2(x1 - 112.0 * k, y + 15.0 * k), Align2::RIGHT_CENTER, &mo(g.ram), fb(13.0), p.text);
                        texte(ui, pos2(x1 - 112.0 * k, y + 30.0 * k), Align2::RIGHT_CENTER, if g.safe { tr!("sûr") } else { tr!("à décider") }, f(11.0), if g.safe { p.accent } else { p.muted });
                        let mut sur_lien = false;
                        if survol {
                            // « Toujours ignorer » et « Détail » (ou le remède direct : WSL, Docker)
                            let ig = galley(ui, tr!("Toujours ignorer"), f(11.5), p.text);
                            let ri = Rect::from_min_size(pos2(x1 - ig.size().x, y + 15.0 * k - ig.size().y / 2.0), ig.size());
                            let a = ui.interact(ri.expand(2.0), ui.id().with(("ignorer", g.key)), Sense::click());
                            ui.painter().galley(ri.min, ig, if a.hovered() { p.accent } else { p.text });
                            if a.on_hover_text(tr!("Liste blanche : « {x} »", x = g.rule)).clicked() {
                                acts.push(Action::Whitelist(g.rule.clone()));
                            }
                            let (lib, act) = match &g.fix {
                                // la vraie cause se règle dans la vue Démarrage
                                Fix::KillTree if revenu.as_ref().is_some_and(|r| r.1) => (tr!("Démarrage"), Action::SetView(crate::app::View::Startup)),
                                Fix::KillTree => (tr!("Détail"), Action::Select(g.key)),
                                Fix::WslShutdown => (tr!("Arrêter WSL"), Action::Clean(vec![g.key])),
                                Fix::DockerStop(_) => ("docker stop", Action::Clean(vec![g.key])),
                                Fix::DockerQuit => (tr!("Quitter Docker"), Action::Clean(vec![g.key])),
                            };
                            let dg = galley(ui, lib, f(11.5), p.muted);
                            let rd = Rect::from_min_size(pos2(x1 - dg.size().x, y + 30.0 * k - dg.size().y / 2.0), dg.size());
                            let b = ui.interact(rd.expand(2.0), ui.id().with(("detail", g.key)), Sense::click());
                            ui.painter().galley(rd.min, dg, if b.hovered() { p.accent } else { p.muted });
                            if b.clicked() {
                                acts.push(act);
                            }
                            sur_lien = a_ou(ui, ri, rd);
                        }
                        let resp = resp.on_hover_ui(|ui| {
                            ui.set_max_width(480.0);
                            ui.label(egui::RichText::new(&g.reason).strong());
                            if let Some(c) = &g.cmd {
                                ui.label(egui::RichText::new(c).monospace().size(11.0).color(p.muted));
                            }
                        });
                        if resp.clicked() && !sur_lien {
                            basculer = Some((g.key, !on));
                        }
                    }
                    y += 42.0 * k;
                }
            }
            if let Some((k, on)) = basculer {
                self.checked.insert(k, on);
            }
        });

        // --- barre d'action ---
        hl(ui, m.left(), m.right(), ay, p.border);
        let lib = tr!("Nettoyer · {s}", s = go(sel_ram));
        let g = galley(ui, &lib, fb(12.5), p.on_accent);
        let bt = Rect::from_min_size(pos2(x0, ay + 12.0), vec2(33.0 + g.size().x + 15.0, 30.0));
        let actif = !sel.is_empty() && self.busy == 0;
        let resp = ui.interact(bt, ui.id().with("nettoyer"), if actif { Sense::click() } else { Sense::hover() });
        let fond = if !actif { p.soft } else if resp.is_pointer_button_down_on() { theme::blend(p.accent, p.text, 0.15) } else if resp.hovered() { theme::blend(p.accent, Color32::WHITE, 0.08) } else { p.accent };
        ui.painter().rect_filled(bt, cr(6.0), fond);
        let fg = if actif { p.on_accent } else { p.muted };
        icone(ui, pos2(bt.left() + 17.0, bt.center().y), 15.0, Icon::Broom, fg);
        texte(ui, pos2(bt.left() + 33.0, bt.center().y), Align2::LEFT_CENTER, &lib, fb(12.5), fg);
        if resp.on_hover_text(tr!("Avec leurs descendants, après confirmation")).clicked() {
            acts.push(Action::Clean(sel.clone()));
        }
        let mut milieu = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(bt.right() + 16.0, bt.top()), pos2(x1 - 110.0, bt.bottom()))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        if self.toasts.current().is_some() {
            self.toasts.ui(&mut milieu, &p);
        } else if self.busy > 0 {
            milieu.label(egui::RichText::new(tr!("Nettoyage en cours…")).size(12.0).color(p.muted));
        } else if !self.ghosts.is_empty() {
            milieu.label(egui::RichText::new(tr!("{a} / {b}", a = sel.len(), b = self.ghosts.len())).size(12.0).color(p.muted));
        }
        if !self.ghosts.is_empty() {
            let tous = self.ghosts.iter().all(|g| self.coche(g));
            let t = galley(ui, if tous { tr!("Tout décocher") } else { tr!("Tout cocher") }, f(12.0), p.text);
            let rt = Rect::from_min_size(pos2(x1 - t.size().x, bt.center().y - t.size().y / 2.0), t.size());
            let r = ui.interact(rt.expand(3.0), ui.id().with("tout"), Sense::click());
            ui.painter().galley(rt.min, t, if r.hovered() { p.accent } else { p.text });
            if r.clicked() {
                for g in &self.ghosts {
                    self.checked.insert(g.key, !tous);
                }
            }
        }
        self.actions.extend(acts);
    }

    // =========================================================================================
    // Colonne de droite : avant de jouer
    // =========================================================================================

    pub fn draw_avant_jeu(&mut self, ui: &mut Ui, rp: Rect) {
        let p = self.pal;
        let k = self.k();
        let (x0, x1) = (rp.left() + 22.0, rp.right() - 22.0);
        let w = x1 - x0;
        let mut acts: Vec<Action> = Vec::new();
        let mut y = rp.top() + 26.0 * k;
        texte(ui, pos2(x0, y), Align2::LEFT_CENTER, &tr!("Avant de jouer").to_uppercase(), fb(10.5), p.muted);
        texte(ui, pos2(x1, y), Align2::RIGHT_CENTER, &self.touches("game"), f(11.5), p.muted);
        y += 28.0 * k;

        // --- le dernier jeu : son pic, la RAM disponible maintenant et après nettoyage ---
        let safe = self.safe_ghosts();
        let safe_ram: u64 = safe.iter().map(|g| g.ram).sum();
        let jeu = self.s.game_peaks.values().max_by_key(|g| g.seen).cloned();
        // le jeu tourne déjà : ce qu'il occupe ne compte pas contre lui
        let sien: u64 = jeu.iter().flat_map(|g| self.snap.iter().flat_map(|s| &s.procs).filter(|q| q.path.as_deref() == Some(&*g.path))).map(|q| q.mem).sum();
        let dispo = self.snap.as_ref().map(|s| s.totals.mem_total.saturating_sub(s.totals.mem_used)).unwrap_or(0) + sien;
        let titre = jeu.as_ref().map(|g| g.name.clone()).unwrap_or_else(|| tr!("Aucun jeu suivi").to_string());
        let tr_ = socle::ui::trunc(ui, &titre, fb(20.0), p.text, w);
        let rt = Rect::from_min_size(pos2(x0, y - tr_.size().y / 2.0), tr_.size());
        ui.painter().galley(rt.min, tr_, p.text);
        let jeux = &self.s.game_peaks;
        let rj = ui.interact(rt, ui.id().with("jeux"), Sense::click());
        if !jeux.is_empty() {
            rj.context_menu(|ui| {
                ui.label(egui::RichText::new(tr!("Oublier")).size(12.0).color(p.muted));
                let mut v: Vec<(&String, &crate::qol::GamePeak)> = jeux.iter().collect();
                v.sort_by_key(|(_, g)| std::cmp::Reverse(g.seen));
                for (cle, g) in v.into_iter().take(8) {
                    if ui.button(format!("{} · {}", g.name, human_bytes(g.peak))).clicked() {
                        acts.push(Action::OublierJeu(cle.clone()));
                        ui.close();
                    }
                }
            });
        }
        rj.on_hover_ui(|ui| {
            if jeux.is_empty() {
                ui.label(tr!("Les jeux lancés apparaissent ici"));
                return;
            }
            let mut v: Vec<&crate::qol::GamePeak> = jeux.values().collect();
            v.sort_by(|a, b| b.seen.cmp(&a.seen));
            egui::Grid::new("jeux").num_columns(3).spacing(vec2(14.0, 3.0)).show(ui, |ui| {
                for g in v.iter().take(8) {
                    let manque = crate::qol::missing(g.peak, dispo);
                    ui.label(&g.name);
                    ui.label(egui::RichText::new(tr!("pic {s}", s = human_bytes(g.peak))).color(p.muted));
                    if manque == 0 {
                        ui.label(egui::RichText::new(tr!("ça passe")).color(p.add));
                    } else {
                        ui.label(egui::RichText::new(tr!("il te manque {m}", m = human_bytes(manque))).color(p.live));
                    }
                    ui.end_row();
                }
            });
        });
        y += 22.0 * k;
        if let Some(g) = &jeu {
            let mut sous = vec![tr!("vu le {d}", d = date_courte(g.seen))];
            if let Some(b) = boutique(&g.path) {
                sous.push(b.to_string());
            }
            sous.push(tr!("pic {s}", s = go(g.peak)));
            let gs = socle::ui::trunc(ui, &sous.join(" · "), f(12.0), p.muted, w);
            ui.painter().galley(pos2(x0, y - gs.size().y / 2.0), gs, p.muted);
        }
        y += 26.0 * k;
        let besoin = jeu.as_ref().map(|g| g.peak + g.peak / 10);
        let apres = dispo + safe_ram;
        let mut barres: Vec<(&str, u64, Color32)> = Vec::new();
        if let Some(b) = besoin {
            barres.push((tr!("Besoin"), b, p.text.gamma_multiply(0.55)));
        }
        barres.push((tr!("Disponible"), dispo, p.live));
        barres.push((tr!("Après nettoyage"), apres, p.accent));
        let plus_grand = barres.iter().map(|b| b.1).max().unwrap_or(0) as f64 / GO;
        let pas = if plus_grand > 16.0 { 8.0 } else { 4.0 };
        let echelle = ((plus_grand / pas).ceil().max(1.0) * pas) as f32;
        let haut_barres = y;
        for (t, v, c) in &barres {
            let r = texte(ui, pos2(x0, y), Align2::LEFT_CENTER, t, f(12.0), p.text);
            if *t == tr!("Besoin") {
                ui.interact(r, ui.id().with("besoin"), Sense::hover()).on_hover_text(tr!("Pic de RAM du jeu, plus 10 %"));
            }
            texte(ui, pos2(x1, y), Align2::RIGHT_CENTER, &format!("{} {}", go1(*v), u_go()), fb(12.5), p.text);
            let b = Rect::from_min_size(pos2(x0, y + 10.0 * k), vec2(w, 9.0));
            ui.painter().rect_filled(b, cr(0.0), p.text.gamma_multiply(0.07));
            let lw = (w * (*v as f64 / GO) as f32 / echelle).min(w);
            ui.painter().rect_filled(Rect::from_min_size(b.min, vec2(lw, 9.0)), cr(0.0), *c);
            y += 38.0 * k;
        }
        if let Some(b) = besoin {
            let bxn = x0 + w * ((b as f64 / GO) as f32 / echelle).min(1.0);
            ui.painter().add(Shape::dashed_line(&[pos2(bxn, haut_barres + 6.0), pos2(bxn, y - 14.0)], Stroke::new(1.0, p.text), 3.0, 3.0));
        }
        let axe = y - 12.0;
        hl(ui, x0, x1, axe, p.border);
        let mut g = 0.0;
        while g <= echelle as f64 + 0.01 {
            let tx = x0 + w * g as f32 / echelle;
            vl(ui, tx, axe, axe + 4.0, p.muted);
            let fin = (g - echelle as f64).abs() < 0.01;
            let al = if g == 0.0 { Align2::LEFT_TOP } else if fin { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
            texte(ui, pos2(tx, axe + 6.0), al, &if fin { format!("{g:.0} {}", u_go()) } else { format!("{g:.0}") }, f(10.0), p.muted);
            g += pas;
        }
        if let Some(b) = besoin {
            y += 22.0 * k;
            let manque = b.saturating_sub(dispo);
            if manque > 0 {
                texte(ui, pos2(x0, y), Align2::LEFT_CENTER, &tr!("Il manque {s}", s = go(manque)), fb(15.0), p.live);
                y += 20.0 * k;
                let reste = b.saturating_sub(apres);
                let t = if reste == 0 { tr!("Après nettoyage : {s} de marge", s = go(apres - b)) } else { tr!("Après nettoyage : il manque {s}", s = go(reste)) };
                texte(ui, pos2(x0, y), Align2::LEFT_CENTER, &t, f(12.5), p.text);
            } else {
                texte(ui, pos2(x0, y), Align2::LEFT_CENTER, &tr!("Ça passe : {s} de marge", s = go(dispo - b)), fb(15.0), p.add);
                y += 20.0 * k;
            }
            y += 20.0 * k;
        } else {
            y += 22.0 * k;
        }
        // mémoire vidéo : même question que pour la RAM, sur une ligne
        let video = self.snap.as_ref().map(|s| (s.totals.vram_total, s.totals.vram)).filter(|v| v.0 > 0 && self.s.gpu);
        if let (Some(g), Some((totale, utilisee))) = (jeu.as_ref().filter(|g| g.vram > 0), video) {
            // le jeu tourne déjà : ce qu'il occupe ne compte pas contre lui
            let sien: u64 = self.snap.iter().flat_map(|s| &s.procs).filter(|q| q.path.as_deref() == Some(&*g.path)).map(|q| q.gpu_mem).sum();
            let utilisee = utilisee.saturating_sub(sien);
            let manque = crate::qol::manque_vram(g.vram, totale, utilisee);
            // « ça passe » pour la RAM laisse une ligne vide : elle sert
            if besoin.is_some_and(|b| b <= dispo) {
                y -= 14.0 * k;
            }
            let (t, c) = if manque > 0 {
                (tr!("Il manque {s} de mémoire vidéo", s = go(manque)), p.live)
            } else {
                (tr!("Mémoire vidéo : ça passe").to_string(), p.text)
            };
            let aide = if g.vram > totale { tr!("Plus que ta carte ({t}) : baisse les textures", t = go(totale)) } else { tr!("{l} libres sur {t}", l = go(totale.saturating_sub(utilisee)), t = go(totale)) };
            let l = socle::ui::trunc(ui, &t, f(12.5), c, w);
            let r = Rect::from_min_size(pos2(x0, y - 4.0 * k - l.size().y / 2.0), l.size());
            ui.painter().galley(r.min, l, c);
            ui.interact(r, ui.id().with("vram"), Sense::hover()).on_hover_text(format!("{}. {aide}", tr!("pic {s}", s = go(g.vram))));
            y += 18.0 * k;
        }
        hl(ui, x0, x1, y, p.border);
        y += 18.0 * k;

        // --- ce que fait le mode jeu : quatre étapes réelles, un clic les inclut ou les exclut ---
        texte(ui, pos2(x0, y), Align2::LEFT_CENTER, &tr!("Étapes").to_uppercase(), fb(10.5), p.muted);
        y += 12.0 * k;
        let veille = self.trim_candidates();
        let mut noms: Vec<String> = Vec::new();
        let mut veille_ws = 0u64;
        for k in &veille {
            if let Some(pr) = self.proc(*k) {
                veille_ws += pr.ws;
                let n = pr.name.trim_end_matches(".exe").to_string();
                if !noms.contains(&n) {
                    noms.push(n);
                }
            }
        }
        let standby = self.snap.as_ref().and_then(|s| s.totals.standby);
        let plan = self.plan();
        let etapes: [(bool, bool, &str, String); 4] = [
            (self.s.game_kill, !safe.is_empty(), tr!("Fantômes sûrs"), tr!("{n} cibles · {s}|{n} cibles · {s}", n = safe.len(), s = go(safe_ram))),
            (
                self.s.game_trim,
                !veille.is_empty(),
                tr!("Apps en fond"),
                if veille.is_empty() { tr!("aucune").to_string() } else { format!("{} · {}", noms.iter().take(3).cloned().collect::<Vec<_>>().join(", "), tr!("jusqu’à {s}", s = go(veille_ws))) },
            ),
            (
                self.s.game_purge,
                self.elevated,
                tr!("Vider le cache"),
                match (standby, self.elevated) {
                    (Some(b), true) => tr!("{s} de cache", s = go(b)),
                    _ => tr!("admin requis").to_string(),
                },
            ),
            (
                self.s.game_power,
                plan.as_ref().is_some_and(|(_, max)| !max),
                tr!("Plan d’alimentation"),
                match &plan {
                    Some((l, true)) => tr!("{p} : déjà au maximum", p = l),
                    Some((l, false)) => tr!("{p} → Performances élevées", p = l),
                    None => tr!("plan inconnu").to_string(),
                },
            ),
        ];
        let mut bascule = None;
        for (i, (choisi, utile, t, sub)) in etapes.iter().enumerate() {
            let rr = Rect::from_min_max(pos2(x0 - 8.0, y + 2.0 * k), pos2(x1 + 8.0, y + 38.0 * k));
            let resp = ui.interact(rr, ui.id().with(("etape", i)), Sense::click());
            anim::fond(ui, rr, &resp, false, p.hover_bg, p.sel_bg, cr(6.0));
            let actif = *choisi && *utile;
            let c = if actif { p.text } else { p.muted };
            texte(ui, pos2(x0, y + 12.0 * k), Align2::LEFT_CENTER, &(i + 1).to_string(), mono(12.0), p.muted);
            let rt = texte(ui, pos2(x0 + 18.0, y + 12.0 * k), Align2::LEFT_CENTER, t, f(13.0), c);
            if !*choisi {
                // exclue par l'utilisateur : barrée
                hl(ui, rt.left(), rt.right(), rt.center().y + 1.0 * k, p.muted);
            }
            let g = socle::ui::trunc(ui, sub, f(11.5), p.muted, w - 18.0);
            ui.painter().galley(pos2(x0 + 18.0, y + 28.0 * k - g.size().y / 2.0), g, p.muted);
            if resp.on_hover_text(if *choisi { tr!("Inclus") } else { tr!("Exclu") }).clicked() {
                bascule = Some(i);
            }
            y += 40.0 * k;
        }
        match bascule {
            Some(0) => self.s.game_kill = !self.s.game_kill,
            Some(1) => self.s.game_trim = !self.s.game_trim,
            Some(2) => self.s.game_purge = !self.s.game_purge,
            Some(3) => self.s.game_power = !self.s.game_power,
            _ => {}
        }
        y += 6.0 * k;
        let bt = Rect::from_min_size(pos2(x0, y), vec2(w, 34.0 * k));
        let resp = ui.interact(bt, ui.id().with("mode-jeu"), Sense::click());
        let base = if self.game_active { p.live } else { p.accent };
        let fond = if resp.is_pointer_button_down_on() { theme::blend(base, p.text, 0.15) } else if resp.hovered() { theme::blend(base, Color32::WHITE, 0.08) } else { base };
        ui.painter().rect_filled(bt, cr(6.0), fond);
        let fg = if self.game_active { encre(base) } else { p.on_accent };
        icone(ui, pos2(bt.left() + 18.0, bt.center().y), 16.0, Icon::Gamepad, fg);
        texte(ui, pos2(bt.left() + 36.0, bt.center().y), Align2::LEFT_CENTER, if self.game_active { tr!("Quitter le mode jeu") } else { tr!("Lancer le mode jeu") }, fb(13.5), fg);
        if !self.game_active {
            texte(ui, pos2(bt.right() - 12.0, bt.center().y), Align2::RIGHT_CENTER, &self.touches("game"), f(11.5), fg.gamma_multiply(0.75));
        }
        let aide = if self.game_active { tr!("Restaure le plan, réveille les apps") } else { tr!("« Quitter » remet tout comme avant") };
        if resp.on_hover_text(aide).clicked() {
            acts.push(if self.game_active { Action::GameExit } else { Action::GameMode });
        }
        y = bt.bottom() + 18.0 * k;
        hl(ui, x0, x1, y, p.border);
        y += 18.0 * k;

        // --- journal de la semaine ---
        let now = crate::journal::now();
        let aujourdhui = jour(now);
        let mut jours = [0u64; 7];
        let mut par_nom: std::collections::HashMap<&str, (u64, usize)> = std::collections::HashMap::new();
        for r in &self.journal {
            let d = aujourdhui - jour(r.t);
            if (0..7).contains(&d) {
                jours[(6 - d) as usize] += r.bytes;
                let e = par_nom.entry(r.name.as_str()).or_default();
                e.0 += r.bytes;
                e.1 += 1;
            }
        }
        let semaine: u64 = jours.iter().sum();
        texte(ui, pos2(x0, y), Align2::LEFT_CENTER, &tr!("Récupéré · 7 jours").to_uppercase(), fb(10.5), p.muted);
        texte(ui, pos2(x1, y), Align2::RIGHT_CENTER, &go(semaine), fb(12.5), p.text);
        let g = Rect::from_min_max(pos2(x0 + 26.0, y + 16.0 * k), pos2(x1, rp.bottom() - 58.0));
        if g.height() >= 40.0 {
            let max = jours.iter().copied().max().unwrap_or(0) as f64 / GO;
            let haut = if max <= 1.0 { 1.0 } else if max <= 2.0 { 2.0 } else { (max / 5.0).ceil() * 5.0 };
            for (v, t) in [(0.0, "0".to_string()), (haut / 2.0, virgule(format!("{}", haut / 2.0))), (haut, format!("{} {}", virgule(format!("{haut}")), u_go()))] {
                let yy = g.bottom() - g.height() * (v / haut) as f32;
                hl(ui, g.left(), g.right(), yy, if v == 0.0 { p.border } else { p.border.gamma_multiply(0.5) });
                texte(ui, pos2(g.left() - 6.0, yy), Align2::RIGHT_CENTER, &t, f(9.5), p.muted);
            }
            let pas = g.width() / 7.0;
            for (i, v) in jours.iter().enumerate() {
                let cx = g.left() + pas * (i as f32 + 0.5);
                let vg = *v as f64 / GO;
                let h = g.height() * (vg / haut) as f32;
                let c = if i == 6 { p.accent } else { p.text.gamma_multiply(0.4) };
                if vg >= 0.05 {
                    ui.painter().rect_filled(Rect::from_min_max(pos2(cx - pas * 0.28, g.bottom() - h), pos2(cx + pas * 0.28, g.bottom())), cr(0.0), c);
                    texte(ui, pos2(cx, g.bottom() - h - 2.0), Align2::CENTER_BOTTOM, &virgule(format!("{vg:.1}")), f(9.5), p.muted);
                }
                texte(ui, pos2(cx, g.bottom() + 4.0), Align2::CENTER_TOP, nom_jour(aujourdhui - 6 + i as i64), f(10.5), if i == 6 { p.text } else { p.muted });
            }
            // détail des dernières actions au survol du graphique
            let journal = &self.journal;
            ui.interact(g, ui.id().with("journal"), Sense::hover()).on_hover_ui(|ui| {
                if journal.is_empty() {
                    ui.label(egui::RichText::new(tr!("Rien")).color(p.muted));
                    return;
                }
                egui::Grid::new("jr").num_columns(4).spacing(vec2(16.0, 3.0)).show(ui, |ui| {
                    for r in journal.iter().rev().take(25) {
                        ui.label(egui::RichText::new(crate::journal::ago(r.t)).color(p.muted).size(11.5));
                        ui.label(egui::RichText::new(tr!(&r.what)).size(11.5));
                        ui.label(egui::RichText::new(crate::ui::journal_name(&r.name)).size(11.5));
                        ui.label(egui::RichText::new(human_bytes(r.bytes)).color(p.add).size(11.5));
                        ui.end_row();
                    }
                });
            });
        }
        let mut top: Vec<(&str, (u64, usize))> = par_nom.into_iter().collect();
        top.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        let bas = match top.first() {
            Some((n, (b, _))) => tr!("N° 1 : {x} · {s}", x = crate::ui::journal_name(n), s = go(*b)),
            None => tr!("Rien").to_string(),
        };
        let gb = socle::ui::trunc(ui, &bas, f(12.0), p.muted, w);
        ui.painter().galley(pos2(x0, rp.bottom() - 18.0 - gb.size().y / 2.0), gb, p.muted);
        self.actions.extend(acts);
    }
}

/// Blanc ou encre presque noire, le plus lisible sur `fond`.
fn encre(fond: Color32) -> Color32 {
    let noir = theme::hex(0x0A0A0C);
    if theme::couleur::contraste(Color32::WHITE, fond) >= theme::couleur::contraste(noir, fond) { Color32::WHITE } else { noir }
}

fn galley(ui: &Ui, s: &str, font: FontId, c: Color32) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout_no_wrap(s.to_string(), font, c)
}

/// Le pointeur est sur l'un des deux liens d'une ligne (le clic ne coche pas la case).
fn a_ou(ui: &Ui, a: Rect, b: Rect) -> bool {
    ui.rect_contains_pointer(a.expand(2.0)) || ui.rect_contains_pointer(b.expand(2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        socle::i18n::init(&[("en", include_str!("../lang/en.txt"))], "fr");
        assert_eq!(mo(846 << 20), "846 Mo");
        assert_eq!(mo(1184 << 20), "1\u{202F}184 Mo");
        assert_eq!(go(7_301_444_403), "6,8 Go");
        assert_eq!(nom_jour(0), "jeu", "1er janvier 1970 : jeudi");
    }
}
