//! Dessin de l'interface (mêmes composants que l'Explorateur : barre d'outils, volet latéral,
//! liste virtualisée, barre d'état, palette, fenêtres modales).
use crate::app::{human_bytes, human_rate, pct, pct_int, Action, App, Col, Confirm, Hist, View};
use crate::chasse;
use crate::hunter;
use crate::sampler::{Key, Proc};
use crate::sys::Prio;
use egui::{pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui};
use socle::icons::{self, Icon, Look};
use socle::tr;
use socle::ui::Command;
use std::sync::Arc;

/// Petite icône vectorielle dans un rectangle (couleur du thème).
fn ico(ui: &Ui, center: egui::Pos2, size: f32, icon: Icon, c: Color32) {
    icons::paint(ui.painter(), Rect::from_center_size(center, vec2(size, size)), icon, c);
}

/// Libellé précédé d'une icône (remplace les emoji dans les labels), à la ligne s'il est trop long.
fn icon_label(ui: &mut Ui, icon: Icon, text: impl Into<String>, size: f32, color: Color32) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(size + 2.0, size + 2.0), Sense::hover());
        icons::paint(ui.painter(), r, icon, color);
        ui.add(egui::Label::new(RichText::new(text.into()).size(size).color(color)).wrap())
    })
    .inner
}


fn trunc(ui: &Ui, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(8.0));
    ui.painter().layout_job(job)
}

fn text_left(ui: &Ui, rect: Rect, x: f32, text: &str, font: FontId, color: Color32, max_w: f32) -> f32 {
    let g = trunc(ui, text, font, color, max_w);
    let w = g.size().x;
    let y = rect.center().y - g.size().y / 2.0;
    ui.painter().galley(pos2(x, y), g, color);
    w
}

fn text_right(ui: &Ui, rect: Rect, right: f32, text: &str, font: FontId, color: Color32) {
    ui.painter().text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, text, font, color);
}

fn section(ui: &mut Ui, p: &socle::theme::Palette, t: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(t.to_uppercase()).size(11.0).color(p.muted).strong());
    ui.add_space(2.0);
}

/// Courbe d'historique remplie (aire sous la courbe en maillage, ligne par-dessus).
/// Axe du temps des graphiques : la dernière mesure à droite, `duree` secondes sur toute la largeur.
/// Des mesures espacées (fenêtre réduite, jeu) sont dessinées espacées.
#[derive(Clone)]
struct Axe {
    /// secondes avant la dernière mesure, de la plus ancienne à la plus récente
    recul: Vec<f32>,
    duree: f32,
}

impl Axe {
    fn de(app: &App) -> Axe {
        let fin = app.hist.temps.back().copied();
        Axe { recul: app.hist.temps.iter().map(|t| fin.map_or(0.0, |f| f.duration_since(*t).as_secs_f32())).collect(), duree: app.duree_graphique() }
    }
    fn x(&self, rect: Rect, i: usize) -> f32 {
        rect.right() - self.recul.get(i).copied().unwrap_or(0.0) / self.duree.max(1.0) * rect.width()
    }
    /// Mesure la plus proche de `x`.
    fn indice(&self, rect: Rect, x: f32) -> Option<usize> {
        let pas = rect.width() / crate::app::HIST as f32;
        (0..self.recul.len()).map(|i| (i, (self.x(rect, i) - x).abs())).min_by(|a, b| a.1.total_cmp(&b.1)).filter(|(i, d)| *i > 0 || *d <= pas * 2.0).map(|(i, _)| i)
    }
}

/// Courbe de `h`, coupée là où rien n'a été mesuré.
fn graph(ui: &Ui, rect: Rect, axe: &Axe, h: &Hist, max: f32, color: Color32, fill: bool) {
    let max = max.max(1e-6);
    let debut = axe.recul.len().saturating_sub(h.0.len());
    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(h.0.len());
    let mut mesh = egui::Mesh::default();
    let fc = color.gamma_multiply(0.22);
    let mut tracer = |pts: &mut Vec<egui::Pos2>| {
        if pts.len() > 1 {
            for (i, pt) in pts.iter().enumerate().filter(|_| fill) {
                let b = mesh.vertices.len() as u32;
                mesh.colored_vertex(*pt, fc);
                mesh.colored_vertex(pos2(pt.x, rect.bottom()), fc);
                if i > 0 {
                    mesh.add_triangle(b - 2, b - 1, b);
                    mesh.add_triangle(b - 1, b + 1, b);
                }
            }
            ui.painter().add(egui::Shape::line(std::mem::take(pts), Stroke::new(1.5, color)));
        }
        pts.clear();
    };
    for (i, v) in h.0.iter().enumerate() {
        if v.is_nan() {
            tracer(&mut pts);
        } else {
            pts.push(pos2(axe.x(rect, debut + i), rect.bottom() - (v / max).clamp(0.0, 1.0) * rect.height()));
        }
    }
    tracer(&mut pts);
    if !mesh.is_empty() {
        ui.painter().add(egui::Shape::mesh(mesh));
    }
}

/// Intensité 0..1 pour colorer les cellules (comme le Gestionnaire des tâches).
fn heat(col: Col, p: &Proc, agg: Option<&crate::app::Agg>, ncpu: u32) -> f32 {
    let _ = ncpu;
    let v = match col {
        Col::Cpu => agg.map(|a| a.cpu).unwrap_or(p.cpu) / 50.0,
        Col::Mem => (agg.map(|a| a.mem).unwrap_or(p.mem) as f32 / (1536.0 * 1048576.0)).powf(0.8),
        Col::Disk => (agg.map(|a| a.disk).unwrap_or(p.disk) as f32 / (50.0 * 1048576.0)).sqrt(),
        Col::Gpu => agg.map(|a| a.gpu).unwrap_or(p.gpu) / 60.0,
        Col::GpuMem => (agg.map(|a| a.gpu_mem).unwrap_or(p.gpu_mem) as f32 / (2048.0 * 1048576.0)).sqrt(),
        _ => 0.0,
    };
    v.clamp(0.0, 1.0)
}

impl App {
    /// Taille du texte (au moins 1 : les positions suivent un texte agrandi, jamais rétréci).
    pub fn k(&self) -> f32 {
        self.hab.apparence.taille_texte.max(1.0)
    }

    /// Hauteur d'une ligne de processus : celle de l'identité (28) × densité × taille du texte.
    fn ligne(&self) -> f32 {
        (self.hab.ligne() * self.k()).round()
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        if self.rows_dirty {
            self.rebuild_rows();
        }
        let p = self.pal;
        let s = ui.max_rect();
        chasse::COINS.store((f32::from(self.hab.arrondi()) / f32::from(socle::theme::identite::VIGIE.perso.arrondi)).to_bits(), std::sync::atomic::Ordering::Relaxed);
        // marges × densité, colonne « Avant de jouer » × taille du texte
        let (k, d) = (self.k(), self.hab.densite());
        let (marge, ecart, col) = ((20.0 * d).round(), (chasse::ECART * d).round(), (chasse::COL_JEU * k).round());
        let rayon = f32::from(self.hab.arrondi());
        // maquette « Chasse » : panneau principal + colonne « Avant de jouer » (vue Chasseur, fenêtre assez grande)
        let jeu = self.s.view == View::Hunter && s.width() >= 1100.0 - chasse::COL_JEU + col && s.height() >= 560.0;
        let m = if jeu {
            Rect::from_min_max(s.min + vec2(marge, marge), pos2(s.right() - marge - col - ecart, s.bottom() - marge))
        } else {
            s.shrink(marge)
        };
        chasse::verre(ui, &self.hab, m, rayon);
        let haut = self.draw_tabs(ui, m, jeu);
        let haut0 = haut;
        let haut = if self.s.view == View::Watch { haut } else { self.draw_bandeau(ui, m, haut) };
        let content = Rect::from_min_max(pos2(m.left(), haut), m.max);
        let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)));
        cu.set_clip_rect(content.intersect(ui.clip_rect()));
        let view = self.s.view;
        if view == View::Hunter {
            // le chasseur se place depuis le haut du panneau : on le descend de la hauteur de la bande d'alerte
            self.draw_hunter(&mut cu, Rect::from_min_max(pos2(m.left(), m.top() + (haut - haut0)), m.max));
        } else {
            self.draw_status(&mut cu);
            if view == View::Procs {
                self.draw_sidebar(&mut cu);
                if self.s.details && self.cursor.is_some() {
                    egui::Panel::right("details")
                        .resizable(true)
                        .default_size(330.0)
                        .min_size(260.0)
                        .frame(Frame::NONE.inner_margin(Margin::same(14)))
                        .show(&mut cu, |ui| self.draw_details(ui));
                }
            }
            egui::CentralPanel::default().frame(Frame::NONE).show(&mut cu, |ui| match view {
                View::Procs => self.draw_procs(ui),
                View::Perf => self.draw_perf(ui),
                View::Watch => self.draw_watch(ui),
                View::Ports => self.draw_ports(ui),
                _ => self.draw_startup(ui),
            });
        }
        if jeu {
            let rp = Rect::from_min_max(pos2(m.right() + ecart, s.top() + marge), s.max - vec2(marge, marge));
            chasse::verre(ui, &self.hab, rp, rayon);
            self.draw_avant_jeu(ui, rp);
        }
        // avancement ou erreur d'une mise à jour, en bas de la fenêtre (rien au repos)
        {
            let largeur = (m.width() - 48.0).max(200.0);
            egui::Area::new(egui::Id::new("maj-bandeau")).order(egui::Order::Foreground).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -(marge + 30.0))).show(ui.ctx(), |ui| {
                ui.set_width(largeur);
                self.maj.bandeau(ui, &p);
            });
        }
        let _ = p;
        self.draw_confirm(ui);
        self.draw_palette(ui);
        self.draw_help(ui);
        self.draw_apparence(ui);
        self.draw_raccourcis(ui);
        // déposer une image sur la fenêtre en fait le fond (dans Vigie, déposer n'a pas d'autre sens)
        if !self.apparence_ouverte && self.hab.gerer_depot(ui.ctx()) {
            self.pal = *self.hab.palette();
        }
    }

    // ---------- Onglets (maquette « Chasse ») ----------
    /// Ligne d'onglets en haut du panneau principal ; renvoie le bas de la ligne.
    fn draw_tabs(&mut self, ui: &mut Ui, m: Rect, jeu: bool) -> f32 {
        use chasse::{f, fb, hl, icone, texte};
        let p = self.pal;
        let (x0, x1) = (m.left() + 24.0, m.right() - 24.0);
        let ny = m.top() + 26.0;
        // fenêtre étroite : onglets resserrés
        let ecart = if m.width() < 1000.0 { 14.0 } else { 24.0 };
        let mut x = x0;
        for (v, t, k) in [(View::Procs, tr!("Processus"), "Ctrl+1"), (View::Hunter, tr!("Chasseur"), "Ctrl+2"), (View::Perf, tr!("Performances"), "Ctrl+3"), (View::Startup, tr!("Démarrage"), "Ctrl+4"), (View::Watch, tr!("Surveillance"), "Ctrl+5"), (View::Ports, "Ports", "Ctrl+6")] {
            let actif = self.s.view == v;
            let w = ui.painter().layout_no_wrap(t.to_string(), if actif { fb(13.0) } else { f(13.0) }, p.text).size();
            let hit = Rect::from_min_max(pos2(x - 8.0, m.top() + 4.0), pos2(x + w.x + 8.0, ny + 16.0));
            let survol = ui.rect_contains_pointer(hit);
            let g = ui.painter().layout_no_wrap(t.to_string(), if actif { fb(13.0) } else { f(13.0) }, if actif || survol { p.text } else { p.muted });
            ui.painter().galley(pos2(x, ny - g.size().y / 2.0), g, p.text);
            if actif {
                ui.painter().rect_filled(Rect::from_min_max(pos2(x, ny + 14.0), pos2(x + w.x, ny + 16.0)), CornerRadius::ZERO, p.accent);
            }
            if ui.interact(hit, ui.id().with(("vue", k)), Sense::click()).on_hover_text(k).clicked() {
                self.s.view = v;
            }
            x += w.x + ecart;
        }
        // à droite : palette (loupe + Ctrl+K), menu, et le mode jeu quand sa colonne n'est pas affichée
        let ck = texte(ui, pos2(x1, ny), Align2::RIGHT_CENTER, "Ctrl+K", f(11.5), p.muted);
        let zk = Rect::from_min_max(pos2(x1 - 52.0 - 10.0, ny - 12.0), pos2(ck.right() + 4.0, ny + 12.0));
        let rk = ui.interact(zk, ui.id().with("palette"), Sense::click());
        icone(ui, pos2(x1 - 52.0, ny), 15.0, Icon::Search, if rk.hovered() { p.text } else { p.muted });
        if rk.on_hover_text(tr!("Palette de commandes")).clicked() {
            self.palette.open();
        }
        let mut xr = x1 - 52.0 - 10.0 - 18.0;
        let maj_visible = self.maj.disponible().is_some();
        let bouton = |ui: &mut Ui, xc: f32, icon: Icon, c: Option<Color32>, tip: &str| -> egui::Response {
            let r = Rect::from_center_size(pos2(xc, ny), vec2(28.0, 28.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            let mut look = Look::tool(&p);
            if let Some(c) = c {
                look.fg = c;
            }
            icons::button(&mut child, icon, 28.0, look, tip)
        };
        let more = bouton(ui, xr, Icon::More, None, tr!("Plus d’options"));
        self.draw_more_menu(&more);
        xr -= 32.0;
        // pastille de mise à jour : un clic installe
        if maj_visible {
            let r = Rect::from_min_max(pos2(xr - 100.0, ny - 12.0), pos2(xr + 14.0, ny + 12.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::right_to_left(Align::Center)));
            self.maj.pastille(&mut child, &p);
            xr -= 104.0;
        }
        if !jeu {
            let (c, tip) = if self.game_active { (Some(p.live), tr!("Mode jeu actif · Quitter").to_string()) } else { (None, self.bulle(tr!("Avant de jouer"), "game")) };
            if bouton(ui, xr, Icon::Gamepad, c, &tip).clicked() {
                self.actions.push(if self.game_active { Action::GameExit } else { Action::GameMode });
            }
            xr -= 32.0;
        }
        // fenêtre étroite : la recherche garde la place, les trois vues de la liste restent dans la palette
        let large = xr - x > 220.0;
        if self.s.view == View::Procs && large {
            let (groupe, tree) = (self.s.par_appli, self.s.tree);
            let mut choix = None;
            let look_c = |on: bool| if on { Some(p.accent) } else { None };
            if bouton(ui, xr, Icon::Tree, look_c(tree && !groupe), &self.bulle(tr!("Arbre parent / enfants"), "tree")).clicked() {
                choix = Some((true, false));
            }
            xr -= 30.0;
            if bouton(ui, xr, Icon::ListView, look_c(!tree && !groupe), &self.bulle(tr!("Liste à plat"), "tree")).clicked() {
                choix = Some((false, false));
            }
            xr -= 30.0;
            if bouton(ui, xr, Icon::Grid, look_c(groupe), tr!("Regrouper par programme")).clicked() {
                choix = Some((tree, true));
            }
            if let Some((t, g)) = choix {
                (self.s.tree, self.s.par_appli) = (t, g);
                self.rows_dirty = true;
            }
            xr -= 22.0;
        }
        if self.s.view == View::Procs {
            // recherche, entre les onglets et les boutons
            let largeur = (xr - x - 8.0).min(300.0);
            if largeur > 120.0 {
                let r = Rect::from_min_max(pos2(x, ny - 15.0), pos2(x + largeur, ny + 15.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
                self.draw_search(&mut child, largeur);
            }
        }
        hl(ui, m.left(), m.right(), ny + 16.0, p.border);
        ny + 16.5
    }

    fn draw_search(&mut self, ui: &mut Ui, largeur: f32) {
        let p = self.pal;
        let id = egui::Id::new("search");
        if self.focus_search {
            ui.memory_mut(|m| m.request_focus(id));
            self.focus_search = false;
        }
        let before = self.filter.clone();
        // Autocomplétion floue (socle) : historique + noms, descriptions et ports en cours
        let r = socle::ui::autocomplete_field(ui, &p, id, &mut self.search_field, &self.search_ac, &mut self.filter, tr!("Nom, PID, :port"), largeur);
        let bulle = r.response.clone();
        if self.filter.is_empty() && !bulle.has_focus() {
            bulle.on_hover_text("cpu>10 · ram>500 · projet:site");
        }
        if self.filter != before {
            self.rows_dirty = true;
        }
        if let Some(t) = &r.submitted {
            if !t.trim().is_empty() {
                self.search_ac.history.record(t.trim());
                self.s.search_history = self.search_ac.history.clone();
            }
            // Entrée : on passe à la liste, sur le premier résultat
            r.response.surrender_focus();
            self.rebuild_rows();
            if let Some(snap) = &self.snap {
                if let Some(row) = self.rows.first() {
                    let k = row.cle(&snap.procs);
                    self.cursor = Some(k);
                    self.anchor = Some(k);
                    self.selected = [k].into_iter().collect();
                    self.scroll_to_cursor = true;
                }
            }
        }
        if r.response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.filter.clear();
            self.rows_dirty = true;
            r.response.surrender_focus();
        }
    }

    fn draw_more_menu(&mut self, more: &egui::Response) {
        let p = self.pal;
        egui::Popup::menu(more).show(|ui| {
            ui.set_min_width(300.0);
            if ui.button(tr!("Palette de commandes…   Ctrl+K")).clicked() {
                self.palette.open();
                ui.close();
            }
            if let Some(v) = self.maj.disponible().map(|r| r.tag.clone())
                && ui.button(tr!("Mettre à jour ({v})", v = v)).clicked()
            {
                self.maj.installer(ui.ctx());
                ui.close();
            }
            if ui.button(tr!("Apparence…")).clicked() {
                self.apparence_ouverte = true;
                ui.close();
            }
            if ui.button(tr!("Raccourcis…")).clicked() {
                self.raccourcis_ouverts = true;
                ui.close();
            }
            ui.menu_button(tr!("Liste blanche ({c})", c = self.s.whitelist.len()), |ui| {
                if self.s.whitelist.is_empty() {
                    ui.label(RichText::new(tr!("Vide")).color(p.muted));
                }
                for r in self.s.whitelist.clone() {
                    if ui.button(format!("{r}  ×")).on_hover_text(tr!("Retirer de la liste blanche")).clicked() {
                        self.actions.push(Action::Unwhitelist(r));
                    }
                }
            });
            ui.separator();
            ui.label(RichText::new(tr!("Rafraîchissement")).color(p.muted).size(12.0));
            ui.horizontal(|ui| {
                for (ms, l) in [(500u64, tr!("0,5 s")), (1000, "1 s"), (2000, "2 s"), (5000, "5 s")] {
                    if ui.selectable_label(self.s.interval_ms == ms, l).clicked() {
                        self.set_interval(ms);
                    }
                }
            });
            let mut gpu = self.s.gpu;
            if ui.checkbox(&mut gpu, tr!("GPU par processus")).on_hover_text(tr!("Désactiver économise un peu de processeur")).changed() {
                self.set_gpu(gpu);
            }
            if ui.checkbox(&mut self.s.hide_system, tr!("Masquer Windows et services")).changed() {
                self.rows_dirty = true;
            }
            ui.checkbox(&mut self.s.details, tr!("Volet de détails"));
            ui.checkbox(&mut self.s.devant, tr!("Toujours devant"));
            ui.checkbox(&mut self.s.confirm_kill, tr!("Confirmer avant de terminer"));
            ui.menu_button(tr!("Colonnes"), |ui| {
                for c in Col::OPTIONAL {
                    let mut on = self.s.cols.contains(&c);
                    if ui.checkbox(&mut on, c.label()).changed() {
                        if on {
                            self.s.cols.push(c);
                            self.s.cols.sort_by_key(|x| Col::OPTIONAL.iter().position(|y| y == x));
                        } else {
                            self.s.cols.retain(|x| *x != c);
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(tr!(socle::i18n::txt::LANGUE));
                if socle::i18n::setting(ui, &mut self.s.langue) {
                    self.s.save();
                }
            });
            ui.separator();
            let mut tm = self.taskmgr;
            if ui
                .checkbox(&mut tm, tr!("Remplacer le Gestionnaire des tâches"))
                .on_hover_text(tr!("Ctrl+Maj+Échap ouvre Lookout. Demande l’admin."))
                .changed()
            {
                self.actions.push(Action::TaskmgrToggle);
            }
            if !self.elevated && ui.button(tr!("Relancer en administrateur")).on_hover_text(tr!("Tous les processus, vider le cache")).clicked() {
                self.actions.push(Action::Elevate);
                ui.close();
            }
            ui.separator();
            if ui.button(tr!("Raccourcis clavier   F1")).clicked() {
                self.help = true;
                ui.close();
            }
        });
    }

    // ---------- Volet latéral : jauges système ----------
    fn draw_sidebar(&mut self, ui: &mut Ui) {
        let p = self.pal;
        // largeur gardée à la taille de texte 100 % ; × taille du texte à l'affichage
        let k = self.k();
        let axe = Axe::de(self);
        let volet = egui::Panel::left("side")
            .resizable(true)
            .default_size(self.s.side_w * k)
            .min_size(180.0 * k)
            .max_size(320.0 * k)
            .frame(Frame::NONE.inner_margin(Margin::symmetric(12, 14)))
            .show(ui, |ui| {
                let Some(snap) = self.snap.clone() else {
                    ui.label(RichText::new(tr!("Mesure…")).color(p.muted));
                    return;
                };
                // fenêtre basse : le volet défile au lieu de déborder sur la barre d'état
                egui::ScrollArea::vertical().id_salt("volet").auto_shrink([false, false]).show(ui, |ui| {
                let t = &snap.totals;
                section(ui, &p, tr!("Système"));
                let mem_frac = t.mem_used as f32 / t.mem_total.max(1) as f32 * 100.0;
                let disk = t.disk_read + t.disk_write;
                let net = t.net_rx + t.net_tx;
                let disk_max = self.hist.disk.max().max(1024.0 * 1024.0);
                let net_max = self.hist.net.max().max(256.0 * 1024.0);
                let gauges: [(&str, String, &Hist, f32, Color32); 5] = [
                    (tr!("Processeur"), pct(t.cpu), &self.hist.cpu, 100.0, p.accent),
                    (tr!("Mémoire"), format!("{} · {}", human_bytes(t.mem_used), pct_int(mem_frac)), &self.hist.mem, 100.0, p.add),
                    (tr!("GPU"), if self.s.gpu { pct(t.gpu) } else { tr!("désactivé").into() }, &self.hist.gpu, 100.0, p.live),
                    (tr!("Disque"), human_rate(disk), &self.hist.disk, disk_max, p.del),
                    (tr!("Réseau"), human_rate(net), &self.hist.net, net_max, p.accent),
                ];
                for (label, val, h, max, color) in gauges {
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
                    let on = self.s.view == View::Perf;
                    let bg = if r.hovered() { p.hover_bg } else if on { p.soft } else { Color32::TRANSPARENT };
                    ui.painter().rect_filled(rect, chasse::cr(7.0), bg);
                    ui.painter().text(pos2(rect.left() + 10.0, rect.top() + 12.0), Align2::LEFT_CENTER, label, FontId::proportional(12.5), p.text);
                    ui.painter().text(pos2(rect.right() - 10.0, rect.top() + 12.0), Align2::RIGHT_CENTER, &val, FontId::proportional(12.0), p.muted);
                    let g = Rect::from_min_max(pos2(rect.left() + 10.0, rect.top() + 24.0), pos2(rect.right() - 10.0, rect.bottom() - 5.0));
                    ui.painter().rect_filled(g, chasse::cr(3.0), p.code);
                    graph(ui, g.shrink(1.0), &axe, h, max, color, true);
                    if r.on_hover_text(tr!("Voir les graphiques (Ctrl+Maj+G)")).clicked() {
                        self.s.view = View::Perf;
                    }
                }
                ui.add_space(8.0);
                section(ui, &p, tr!("Chasseur de RAM"));
                let total: u64 = self.ghosts.iter().map(|g| g.ram).sum();
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                let bg = if r.hovered() { p.hover_bg } else if self.s.view == View::Hunter { p.soft } else { Color32::TRANSPARENT };
                ui.painter().rect_filled(rect, chasse::cr(7.0), bg);
                let (big, small, c) = if self.ghosts.is_empty() {
                    (tr!("Rien à chasser").to_string(), String::new(), p.add)
                } else {
                    (tr!("{s} récupérables", s = human_bytes(total)), format!("{} · {}", tr!("{n} fantôme|{n} fantômes", n = self.ghosts.len()), tr!("{n} sûr|{n} sûrs", n = self.ghosts.iter().filter(|g| g.safe).count())), p.live)
                };
                ico(ui, pos2(rect.left() + 18.0, rect.top() + 16.0), 16.0, Icon::Ghost, c);
                ui.painter().text(pos2(rect.left() + 32.0, rect.top() + 16.0), Align2::LEFT_CENTER, big, FontId::proportional(13.5), c);
                ui.painter().text(pos2(rect.left() + 10.0, rect.top() + 36.0), Align2::LEFT_CENTER, small, FontId::proportional(11.5), p.muted);
                if r.clicked() {
                    self.s.view = View::Hunter;
                }
                // V2 : sieste de projet
                if !self.projects.is_empty() {
                    ui.add_space(8.0);
                    section(ui, &p, tr!("Projets"));
                    for pr in self.projects.clone().iter().take(6) {
                        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                        if r.hovered() {
                            ui.painter().rect_filled(rect, chasse::cr(7.0), p.hover_bg);
                        }
                        let asleep = pr.asleep();
                        let c = if asleep { p.muted } else { p.text };
                        ui.painter().text(pos2(rect.left() + 10.0, rect.top() + 12.0), Align2::LEFT_CENTER, &pr.name, FontId::proportional(13.0), c);
                        let sub = if asleep { tr!("endormi · {n} processus|endormi · {n} processus", n = pr.keys.len()) } else { format!("{} · {}", tr!("{n} processus|{n} processus", n = pr.keys.len()), human_bytes(pr.ram)) };
                        ui.painter().text(pos2(rect.left() + 10.0, rect.top() + 29.0), Align2::LEFT_CENTER, sub, FontId::proportional(11.0), p.muted);
                        let br = Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(28.0, 28.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(br));
                        let (icon, tip) = if asleep { (Icon::Bolt, tr!("Réveiller le projet")) } else { (Icon::Sleep, tr!("Endormir : libère sa RAM sans rien fermer")) };
                        if icons::button(&mut child, icon, 28.0, Look::tool(&p), tip).clicked() {
                            self.actions.push(if asleep { Action::WakeProject(pr.dir.clone()) } else { Action::SleepProject(pr.dir.clone()) });
                        }
                    }
                }
                ui.add_space(8.0);
                if self.elevated {
                    icon_label(ui, Icon::Shield, tr!("administrateur"), 11.5, p.add);
                } else if icons::wide(ui, Icon::Shield, tr!("Relancer en admin"), "", 170.0, None, &p)
                    .on_hover_text(tr!("Tous les processus, vider le cache"))
                    .clicked()
                {
                    self.actions.push(Action::Elevate);
                }
                });
            });
        // retenue seulement quand on la change à la souris : la relire à chaque image la faisait dériver
        if ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
            self.s.side_w = volet.response.rect.width() / k;
        }
    }

    // ---------- Barre d'état ----------
    fn draw_status(&mut self, ui: &mut Ui) {
        let p = self.pal;
        egui::Panel::bottom("status").frame(Frame::NONE.inner_margin(Margin::symmetric(24, 6))).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(snap) = &self.snap {
                    let t = &snap.totals;
                    let mut txt = format!("{} · CPU {} · RAM {} / {}", tr!("{n} processus|{n} processus", n = snap.procs.len()), pct(t.cpu), human_bytes(t.mem_used), human_bytes(t.mem_total));
                    let mut plus = format!(
                        "{}\n{} · {}",
                        tr!("engagée {c} / {l}", c = human_bytes(t.commit), l = human_bytes(t.commit_limit)),
                        tr!("{n} threads", n = fmt_int(t.threads as u64)),
                        tr!("{n} handles", n = fmt_int(t.handles as u64))
                    );
                    if let Some(sb) = t.standby {
                        plus += &format!("\n{}", tr!("en veille {s}", s = human_bytes(sb)));
                    }
                    if !self.selected.is_empty() {
                        let vises = self.targets();
                        let mem: u64 = vises.iter().filter_map(|k| self.proc(*k)).map(|p| p.mem).sum();
                        txt += &format!(" · {}, {}", tr!("{n} sélectionné|{n} sélectionnés", n = vises.len()), human_bytes(mem));
                    }
                    ui.label(RichText::new(txt).color(p.muted).size(12.0)).on_hover_text(plus);
                }
                if let Some((k, nom)) = self.tetu() {
                    ui.label(RichText::new(tr!("{x} ne se ferme pas", x = nom)).color(p.live).size(12.0)).on_hover_text(tr!("Il attend peut-être une réponse"));
                    if ui.small_button(tr!("Terminer")).clicked() {
                        self.actions.push(Action::Kill(vec![k], false));
                    }
                }
                self.toasts.ui(ui, &p);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(snap) = &self.snap {
                        ui.label(RichText::new(format!("{:.0} ms", snap.cost_ms)).color(p.muted).size(12.0))
                            .on_hover_text(format!("{}\n{}", tr!("mesure {m} ms · image {i} ms", m = format!("{:.1}", snap.cost_ms), i = format!("{:.0}", self.last_frame_ms)), snap.parts));
                    }
                    if !self.a_reveiller.is_empty() && ui.small_button(tr!("{n} suspendu|{n} suspendus", n = self.a_reveiller.len())).on_hover_text(tr!("Tout réveiller")).clicked() {
                        self.actions.push(Action::ToutReveiller);
                    }
                    if self.freeze {
                        icon_label(ui, Icon::Pause, tr!("ordre figé"), 12.0, p.live).on_hover_text(tr!("Souris sur la liste : les lignes ne bougent plus"));
                    }
                });
            });
        });
    }

    // ---------- Liste des processus ----------
    fn sort_header(&mut self, ui: &mut Ui, rect: Rect, col: Col, right: bool) {
        let p = self.pal;
        let r = ui.interact(rect, ui.id().with(("hdr", col.label())), Sense::click());
        let txt = col.label().to_uppercase();
        let color = if r.hovered() || self.s.sort == col { p.text } else { p.muted };
        let chevron = (self.s.sort == col).then(|| if self.s.asc { Icon::ChevronUp } else { Icon::ChevronDown });
        if right {
            let x = rect.right() - 6.0 - if chevron.is_some() { 14.0 } else { 0.0 };
            text_right(ui, rect, x, &txt, FontId::proportional(11.0), color);
            if let Some(ch) = chevron {
                ico(ui, pos2(rect.right() - 11.0, rect.center().y), 11.0, ch, color);
            }
        } else {
            let w = text_left(ui, rect, rect.left(), &txt, FontId::proportional(11.0), color, rect.width() - 16.0);
            if let Some(ch) = chevron {
                ico(ui, pos2(rect.left() + w + 9.0, rect.center().y), 11.0, ch, color);
            }
        }
        if r.clicked() {
            if self.s.sort == col {
                self.s.asc = !self.s.asc;
            } else {
                self.s.sort = col;
                self.s.asc = col == Col::Name || col == Col::Pid;
            }
            self.freeze = false;
            self.rank.clear();
            self.rows_dirty = true;
        }
    }

    fn draw_procs(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Some(snap) = self.snap.clone() else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(tr!("Première mesure…")).color(p.muted)));
            return;
        };
        let full = ui.available_rect_before_wrap();
        // colonnes de droite à gauche
        let mut cols: Vec<(Col, f32, f32)> = Vec::new(); // (col, x_gauche, x_droite)
        let mut x = full.right() - 12.0;
        let k = self.k();
        let mut avail = full.width() - 260.0 * k;
        // place limitée : les colonnes les plus utiles d'abord, puis affichées dans leur ordre habituel
        let mut gardees: Vec<Col> = Vec::new();
        for c in [Col::Mem, Col::Cpu, Col::Gpu, Col::Disk, Col::Ports, Col::Status, Col::GpuMem, Col::Pid, Col::Threads] {
            let w = (c.width() * k).round();
            if self.s.cols.contains(&c) && avail >= w {
                avail -= w;
                gardees.push(c);
            }
        }
        for &c in self.s.cols.iter().rev().filter(|c| gardees.contains(c)) {
            let w = (c.width() * k).round();
            cols.push((c, x - w, x));
            x -= w;
        }
        cols.reverse();
        let name_right = x - 8.0;
        let header = Rect::from_min_size(full.min, vec2(full.width(), (40.0 * k).round()));
        ui.painter().line_segment([header.left_bottom(), header.right_bottom()], Stroke::new(1.0, p.border));
        let hy = |x0: f32, x1: f32| Rect::from_min_max(pos2(x0, header.top() + 14.0 * k), pos2(x1, header.bottom()));
        let plis = self.s.tree || self.s.par_appli;
        self.sort_header(ui, hy(full.left() + 16.0, name_right - if plis { 34.0 } else { 0.0 }), Col::Name, false);
        if plis {
            let replie = self.tout_replie();
            let r = Rect::from_center_size(pos2(name_right - 16.0, hy(0.0, 0.0).center().y), vec2(24.0, 24.0));
            let mut c = ui.new_child(egui::UiBuilder::new().id_salt("replier").max_rect(r));
            let (icone, aide) = if replie { (Icon::ChevronDown, tr!("Tout déplier")) } else { (Icon::ChevronUp, tr!("Tout replier")) };
            if icons::button(&mut c, icone, 24.0, Look::tool(&p), aide).clicked() {
                self.replier_tout(!replie);
            }
        }
        // totaux dans l'en-tête, comme le Gestionnaire (« 23 % » au-dessus de « Processeur »)
        let t = &snap.totals;
        for &(c, x0, x1) in &cols {
            let right = !matches!(c, Col::Status | Col::Ports);
            let r = if c == Col::Ports { hy(x0 + 14.0, x1) } else if c == Col::Status { hy(x0 + 6.0, x1) } else { hy(x0, x1) };
            self.sort_header(ui, r, c, right);
            let tot = match c {
                Col::Cpu => Some(pct(t.cpu)),
                Col::Mem => Some(pct_int(t.mem_used as f32 / t.mem_total.max(1) as f32 * 100.0)),
                Col::Gpu if self.s.gpu => Some(pct(t.gpu)),
                _ => None,
            };
            if let Some(tot) = tot {
                ui.painter().text(pos2(x1 - 6.0, header.top() + 4.0), Align2::RIGHT_TOP, tot, FontId::proportional(13.0), p.accent);
            }
        }
        ui.advance_cursor_after_rect(header);

        let n = self.rows.len();
        if n == 0 {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.label(RichText::new(tr!("Aucun résultat")).color(p.muted).size(15.0)));
            return;
        }
        let lh = self.ligne();
        let row_full = lh + ui.spacing().item_spacing.y;
        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("procs");
        let list_rect = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
        if self.scroll_to_cursor {
            self.scroll_to_cursor = false;
            if let Some(i) = self.cursor.and_then(|c| self.rows.iter().position(|r| r.cle(&snap.procs) == c)) {
                let off = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::new("procs_off"))).unwrap_or(0.0);
                let vh = list_rect.height();
                let top = i as f32 * row_full;
                if top < off {
                    sa = sa.vertical_scroll_offset(top);
                } else if top + row_full > off + vh {
                    sa = sa.vertical_scroll_offset(top + row_full - vh);
                }
            }
        }
        // ordre figé tant que la souris survole la liste
        let hovering = ui.rect_contains_pointer(list_rect) && !self.palette.is_open();
        if hovering != self.freeze {
            self.freeze = hovering;
            if !hovering {
                self.rows_dirty = true;
            }
        }
        let ghosts: std::collections::HashMap<Key, usize> = self.ghosts.iter().enumerate().map(|(i, g)| (g.key, i)).collect();
        // empruntées le temps du dessin, rendues juste après
        let rows = std::mem::take(&mut self.rows);
        let mut acts: Vec<Action> = Vec::new();
        let mut toggle: Option<Key> = None;
        let mut click: Option<(Key, egui::Modifiers)> = None;
        let mut dbl: Option<Key> = None;
        let mut ctx_menu_key: Option<Key> = None;
        let out = sa.show_rows(ui, lh, n, |ui, range| {
            for ri in range {
                let row = &rows[ri];
                let pr = &snap.procs[row.idx];
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), lh), Sense::click());
                let cle = row.cle(&snap.procs);
                let selected = self.selected.contains(&cle);
                let is_cursor = self.cursor == Some(cle);
                let bg = if selected { p.sel_bg } else if resp.hovered() { p.hover_bg } else { Color32::TRANSPARENT };
                ui.painter().rect_filled(rect.shrink2(vec2(6.0, 0.0)), chasse::cr(6.0), bg);
                if is_cursor && !selected {
                    ui.painter().rect_stroke(rect.shrink2(vec2(6.0, 0.5)), chasse::cr(6.0), Stroke::new(1.0, p.accent.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                }
                // cellules « chaudes »
                for &(c, x0, x1) in &cols {
                    let h = heat(c, pr, row.agg.as_ref(), snap.ncpu);
                    if h > 0.06 {
                        let cell = Rect::from_min_max(pos2(x0 + 2.0, rect.top() + 1.0), pos2(x1, rect.bottom() - 1.0));
                        ui.painter().rect_filled(cell, chasse::cr(4.0), p.live.gamma_multiply(0.05 + h * 0.4));
                    }
                }
                // arbre
                let indent = row.depth as f32 * 16.0;
                let mut xn = rect.left() + 14.0 + indent;
                if self.s.tree || self.s.par_appli {
                    if row.has_kids {
                        let ar = Rect::from_center_size(pos2(xn + 7.0, rect.center().y), vec2(18.0, 22.0));
                        let ar_r = ui.interact(ar, ui.id().with(("tw", cle)), Sense::click());
                        let c = if ar_r.hovered() { p.text } else { p.muted };
                        ico(ui, ar.center(), 13.0, if row.open { Icon::ChevronDown } else { Icon::ChevronRight }, c);
                        if ar_r.clicked() {
                            toggle = Some(cle);
                        }
                    }
                    xn += 18.0;
                }
                // icône
                let ic = Rect::from_center_size(pos2(xn + 8.0, rect.center().y), vec2(16.0, 16.0));
                let mut desc: Option<String> = None;
                let mut drew = false;
                if let Some(path) = pr.path.clone() {
                    if let Some(e) = self.icon(&path) {
                        desc = e.desc.clone();
                        if let Some(tex) = &e.tex {
                            ui.painter().image(tex.id(), ic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                            drew = true;
                        }
                    }
                }
                if !drew {
                    let g = if pr.session == 0 || pr.key.pid <= 4 { Icon::Settings } else { Icon::File };
                    icons::paint(ui.painter(), ic.shrink(1.0), g, p.muted);
                }
                xn += 24.0;
                // nom : description lisible, puis l'exe en gris
                let name_max = name_right - xn;
                let main = desc.as_deref().filter(|d| !d.is_empty() && d.len() < 60).unwrap_or(&pr.name);
                let color = if pr.suspended { p.muted } else { p.text };
                let w = text_left(ui, rect, xn, main, FontId::proportional(13.5), color, name_max);
                let mut xe = xn + w + 8.0;
                if main != &*pr.name && xe < name_right - 40.0 {
                    let w2 = text_left(ui, rect, xe, &pr.name, FontId::proportional(11.5), p.muted, name_right - xe);
                    xe += w2 + 8.0;
                }
                if let Some(a) = &row.agg {
                    if a.count > 1 && !pr.fige && xe < name_right - 30.0 {
                        let badge = format!("{}", a.count);
                        let bw = 12.0 + badge.len() as f32 * 7.0;
                        let br = Rect::from_min_size(pos2(xe, rect.center().y - 9.0), vec2(bw, 18.0));
                        ui.painter().rect_filled(br, chasse::cr(9.0), p.soft);
                        ui.painter().text(br.center(), Align2::CENTER_CENTER, badge, FontId::proportional(11.0), p.muted);
                    }
                }
                if pr.fige && xe < name_right - 40.0 {
                    text_left(ui, rect, xe, tr!("ne répond pas"), FontId::proportional(11.5), p.del, name_right - xe);
                }
                let membres = row.groupe.and_then(|g| self.groupes.get(&g));
                // colonnes
                let f = FontId::proportional(12.5);
                for &(c, x0, x1) in &cols {
                    let a = row.agg.as_ref();
                    match c {
                        Col::Pid | Col::Threads if row.groupe.is_some() => {}
                        Col::Pid => text_right(ui, rect, x1 - 6.0, &pr.key.pid.to_string(), FontId::monospace(12.0), p.muted),
                        Col::Cpu => text_right(ui, rect, x1 - 6.0, &pct(a.map(|a| a.cpu).unwrap_or(pr.cpu)), f.clone(), p.text),
                        Col::Mem => text_right(ui, rect, x1 - 6.0, &human_bytes(a.map(|a| a.mem).unwrap_or(pr.mem)), f.clone(), p.text),
                        Col::Disk => text_right(ui, rect, x1 - 6.0, &human_rate(a.map(|a| a.disk).unwrap_or(pr.disk)), f.clone(), p.text),
                        Col::Gpu => text_right(ui, rect, x1 - 6.0, &pct(a.map(|a| a.gpu).unwrap_or(pr.gpu)), f.clone(), p.text),
                        Col::GpuMem => {
                            let v = a.map(|a| a.gpu_mem).unwrap_or(pr.gpu_mem);
                            text_right(ui, rect, x1 - 6.0, &if v > 0 { human_bytes(v) } else { String::new() }, f.clone(), p.text)
                        }
                        Col::Threads => text_right(ui, rect, x1 - 6.0, &pr.threads.to_string(), f.clone(), p.muted),
                        Col::Ports => {
                            let de = |q: &Proc| q.ports.iter().filter(|x| x.tcp).map(|x| format!(":{}", x.port)).collect::<Vec<_>>();
                            let mut s = match membres {
                                Some(m) => m.iter().filter_map(|k| self.proc(*k)).flat_map(de).collect(),
                                None => de(pr),
                            };
                            s.truncate(3);
                            text_left(ui, rect, x0 + 14.0, &s.join(" "), FontId::monospace(11.5), p.accent, x1 - x0 - 16.0);
                        }
                        Col::Status => {
                            let (s, c, icon) = if pr.fige {
                                (tr!("Ne répond pas"), p.del, Some(Icon::Warning))
                            } else if pr.suspended {
                                (tr!("Suspendu"), p.del, Some(Icon::Pause))
                            } else if membres.map_or(ghosts.contains_key(&pr.key), |m| m.iter().any(|k| ghosts.contains_key(k))) {
                                (tr!("Fantôme"), p.live, Some(Icon::Ghost))
                            } else if pr.window.is_some() {
                                (tr!("App"), p.text, None)
                            } else if pr.session == 0 || pr.key.pid <= 4 {
                                (tr!("Système"), p.muted, None)
                            } else {
                                (tr!("Fond"), p.muted, None)
                            };
                            let prio = Prio::from_base(pr.base_prio);
                            let eco = membres.map_or(self.eco.contains(&pr.key), |m| m.iter().any(|k| self.eco.contains(k)));
                            let s = if eco { format!("{s} · {}", tr!("efficacité")) } else if prio != Prio::Normal && pr.key.pid > 4 { format!("{s} · {}", prio.short()) } else { s.to_string() };
                            let mut x = x0 + 6.0;
                            if let Some(ic) = icon {
                                ico(ui, pos2(x + 6.0, rect.center().y), 12.0, ic, c);
                                x += 16.0;
                            }
                            text_left(ui, rect, x, &s, FontId::proportional(12.0), c, x1 - x - 2.0);
                        }
                        Col::Name => {}
                    }
                }
                let resp = resp.on_hover_ui(|ui| {
                    ui.set_max_width(420.0);
                    ui.label(RichText::new(format!("{} · PID {}", pr.name, pr.key.pid)).strong());
                    if let Some(w) = &pr.window {
                        ui.label(tr!("Fenêtre : {w}", w = w));
                    }
                    if let Some(g) = ghosts.get(&pr.key).and_then(|i| self.ghosts.get(*i)) {
                        icon_label(ui, Icon::Ghost, g.reason.as_str(), 12.5, p.live);
                    }
                    if let Some(path) = &pr.path {
                        ui.label(RichText::new(&**path).color(p.muted).size(11.5));
                    }
                });
                if resp.clicked() {
                    click = Some((cle, ui.input(|i| i.modifiers)));
                }
                if resp.double_clicked() {
                    dbl = Some(cle);
                }
                if resp.secondary_clicked() && !self.selected.contains(&cle) {
                    ctx_menu_key = Some(cle);
                }
                resp.context_menu(|ui| {
                    let vises = if self.selected.contains(&cle) { self.targets() } else { self.deplier(&[cle]) };
                    self.proc_menu(ui, &vises, &mut acts)
                });
            }
        });
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("procs_off"), out.state.offset().y));
        if let Some(k) = ctx_menu_key {
            self.cursor = Some(k);
            self.selected = [k].into_iter().collect();
        }
        if let Some((k, m)) = click {
            if m.command {
                if !self.selected.remove(&k) {
                    self.selected.insert(k);
                }
                self.cursor = Some(k);
                self.anchor = Some(k);
            } else if m.shift {
                let keys = self.row_keys();
                let a = self.anchor.and_then(|a| keys.iter().position(|x| *x == a));
                let b = keys.iter().position(|x| *x == k);
                if let (Some(a), Some(b)) = (a, b) {
                    self.selected = keys[a.min(b)..=a.max(b)].iter().copied().collect();
                }
                self.cursor = Some(k);
            } else {
                self.selected = [k].into_iter().collect();
                self.cursor = Some(k);
                self.anchor = Some(k);
            }
        }
        if let Some(k) = dbl {
            if self.proc(k).map(|p| p.window.is_some()).unwrap_or(false) {
                acts.push(Action::Focus(k));
            } else if self.groupes.contains_key(&k) {
                toggle = Some(k);
            } else {
                self.s.details = true;
            }
        }
        self.rows = rows;
        if let Some(k) = toggle {
            let plis = if self.groupes.contains_key(&k) { &mut self.groupes_ouverts } else { &mut self.collapsed };
            if !plis.remove(&k) {
                plis.insert(k);
            }
            self.rows_dirty = true;
        }
        self.actions.extend(acts);
    }

    /// Menu contextuel d'un ou plusieurs processus.
    fn proc_menu(&self, ui: &mut Ui, keys: &[Key], acts: &mut Vec<Action>) {
        let many = keys.len() > 1;
        let first = keys.first().and_then(|k| self.proc(*k));
        ui.set_min_width(250.0);
        if many {
            ui.label(RichText::new(tr!("{n} processus|{n} processus", n = keys.len())).color(self.pal.muted).size(12.0));
        }
        if let Some(pr) = first {
            if !many && pr.window.is_some() && ui.button(tr!("Basculer vers la fenêtre   Entrée")).clicked() {
                acts.push(Action::Focus(pr.key));
                ui.close();
            }
        }
        if ui.button(tr!("Fermer proprement")).on_hover_text(tr!("Comme le bouton ×")).clicked() {
            acts.push(Action::Close(keys.to_vec()));
            ui.close();
        }
        if ui.button(RichText::new(tr!("Terminer   Suppr")).color(self.pal.del)).clicked() {
            acts.push(Action::Kill(keys.to_vec(), false));
            ui.close();
        }
        if ui.button(RichText::new(tr!("Terminer l’arborescence   Maj+Suppr")).color(self.pal.del)).clicked() {
            acts.push(Action::Kill(keys.to_vec(), true));
            ui.close();
        }
        let susp = first.map(|p| p.suspended).unwrap_or(false);
        if ui.button(tr!("Mettre en veille")).on_hover_text(tr!("Libère sa RAM sans le fermer")).clicked() {
            acts.push(Action::Trim(keys.to_vec()));
            ui.close();
        }
        if ui.button(if susp { tr!("Reprendre   Espace") } else { tr!("Suspendre   Espace") }).clicked() {
            acts.push(Action::Suspend(keys.to_vec(), !susp));
            ui.close();
        }
        ui.menu_button(tr!("Priorité"), |ui| {
            let cur = first.map(|p| Prio::from_base(p.base_prio));
            for pr in Prio::ALL {
                if ui.selectable_label(cur == Some(pr), pr.label()).clicked() {
                    acts.push(Action::Priority(keys.to_vec(), pr));
                    ui.close();
                }
            }
        });
        self.menu_eco(ui, keys, acts);
        ui.separator();
        if let Some(pr) = first {
            if pr.path.is_some() && ui.button(tr!("Ouvrir l’emplacement   Ctrl+E")).clicked() {
                acts.push(Action::OpenLocation(pr.key));
                ui.close();
            }
            ui.menu_button(tr!("Copier"), |ui| {
                if ui.button(tr!("Nom et PID   Ctrl+C")).clicked() {
                    acts.push(Action::Copy(format!("{} ({})", pr.name, pr.key.pid)));
                    ui.close();
                }
                if let Some(path) = &pr.path {
                    if ui.button(tr!("Chemin   Ctrl+Maj+C")).clicked() {
                        acts.push(Action::Copy(path.to_string()));
                        ui.close();
                    }
                }
                if let Some(cmd) = &pr.cmd {
                    if ui.button(tr!("Ligne de commande")).clicked() {
                        acts.push(Action::Copy(cmd.to_string()));
                        ui.close();
                    }
                }
            });
            if let Some(par) = pr.parent {
                if ui.button(tr!("Aller au parent")).clicked() {
                    acts.push(Action::Select(par));
                    ui.close();
                }
            }
            if ui.button(tr!("Rechercher en ligne")).clicked() {
                acts.push(Action::WebSearch(pr.name.to_string()));
                ui.close();
            }
            if ui.button(tr!("Ignorer dans le Chasseur")).on_hover_text(tr!("Ajoute « {x} » à la liste blanche", x = pr.name)).clicked() {
                acts.push(Action::Whitelist(pr.name.to_string()));
                ui.close();
            }
        }
    }

    /// Mode efficacité : pour ces processus, ou toujours pour ce programme.
    fn menu_eco(&self, ui: &mut Ui, keys: &[Key], acts: &mut Vec<Action>) {
        let Some(snap) = &self.snap else { return };
        let intouchables = crate::qol::self_and_ancestors(snap, self.self_pid);
        let vises: Vec<&Proc> = keys.iter().filter_map(|k| self.proc(*k)).filter(|p| self.eco_permis(p, &intouchables)).collect();
        let Some(premier) = vises.first() else {
            ui.add_enabled(false, egui::Button::new(tr!("Mode efficacité"))).on_disabled_hover_text(tr!("Processus protégé ou agent IA"));
            return;
        };
        let mut on = vises.iter().all(|p| self.eco.contains(&p.key)) || (!crate::demo::enabled() && crate::sys::eco_actif(premier.key.pid));
        if ui.checkbox(&mut on, tr!("Mode efficacité")).on_hover_text(tr!("Laisse le processeur aux autres")).clicked() {
            acts.push(Action::Eco(vises.iter().map(|p| p.key).collect(), on));
            ui.close();
        }
        if vises.iter().all(|p| p.name == premier.name) {
            let mut regle = self.s.eco_regles.iter().any(|r| r.eq_ignore_ascii_case(&premier.name));
            if ui.checkbox(&mut regle, tr!("Toujours en efficacité pour {x}", x = premier.name)).on_hover_text(tr!("Tant que Lookout tourne")).clicked() {
                acts.push(Action::EcoRegle(premier.name.to_string(), regle));
                ui.close();
            }
        }
    }

    // ---------- Détails ----------
    /// Volet d'une ligne de groupe : les totaux et les processus, du plus gros au plus petit.
    fn draw_groupe(&mut self, ui: &mut Ui, cles: &[Key]) {
        let p = self.pal;
        let mut v: Vec<Proc> = cles.iter().filter_map(|k| self.proc(*k)).cloned().collect();
        let Some(chef) = v.first().cloned() else { return };
        v.sort_by_key(|x| std::cmp::Reverse(x.mem));
        let icone = chef.path.as_ref().and_then(|pa| self.icons.get(pa));
        let (desc, tex) = (icone.and_then(|e| e.desc.clone()), icone.and_then(|e| e.tex.clone()));
        let mut acts = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(tex) = tex {
                    ui.add(egui::Image::new(&tex).fit_to_exact_size(vec2(28.0, 28.0)));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(desc.as_deref().unwrap_or(&chef.name)).size(16.0).strong());
                    ui.label(RichText::new(if desc.is_some() { format!("{} · {}", chef.name, tr!("{n} processus|{n} processus", n = v.len())) } else { tr!("{n} processus|{n} processus", n = v.len()) }).color(p.muted).size(12.0));
                });
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if chef.window.is_some() && ui.button(tr!("Basculer")).clicked() {
                    acts.push(Action::Focus(chef.key));
                }
                if ui.add(egui::Button::new(RichText::new(tr!("Tout terminer")).color(Color32::WHITE)).fill(p.del)).clicked() {
                    acts.push(Action::Kill(cles.to_vec(), false));
                }
            });
            ui.add_space(10.0);
            egui::Grid::new("groupe").num_columns(2).spacing(vec2(12.0, 5.0)).show(ui, |ui| {
                for (k, t) in [
                    (tr!("Processeur"), pct(v.iter().map(|x| x.cpu).sum())),
                    (tr!("Mémoire"), human_bytes(v.iter().map(|x| x.mem).sum())),
                    (tr!("E/S"), human_rate(v.iter().map(|x| x.disk).sum())),
                    ("GPU", pct(v.iter().map(|x| x.gpu).sum())),
                ] {
                    ui.label(RichText::new(k).color(p.muted).size(12.0));
                    ui.label(RichText::new(t).size(12.0));
                    ui.end_row();
                }
            });
            section(ui, &p, tr!("Processus"));
            for x in v.iter().take(40) {
                ui.horizontal(|ui| {
                    if ui.link(RichText::new(format!("PID {}", x.key.pid)).size(12.0)).on_hover_text(x.cmd.as_deref().unwrap_or("")).clicked() {
                        acts.push(Action::Select(x.key));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(format!("{} · {}", pct(x.cpu), human_bytes(x.mem))).size(12.0).color(p.muted)));
                });
            }
        });
        self.actions.extend(acts);
    }

    fn draw_details(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Some(k) = self.cursor else { return };
        if let Some(cles) = self.groupes.get(&k).cloned() {
            self.draw_groupe(ui, &cles);
            return;
        }
        let Some(pr) = self.proc(k).cloned() else { return };
        let desc = pr.path.as_ref().and_then(|pa| self.icons.get(pa)).and_then(|e| e.desc.clone());
        let mut acts = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(tex) = pr.path.as_ref().and_then(|pa| self.icons.get(pa)).and_then(|e| e.tex.clone()) {
                    ui.add(egui::Image::new(&tex).fit_to_exact_size(vec2(28.0, 28.0)));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(desc.as_deref().unwrap_or(&pr.name)).size(16.0).strong());
                    ui.label(RichText::new(if desc.is_some() { format!("{} · PID {}", pr.name, pr.key.pid) } else { format!("PID {}", pr.key.pid) }).color(p.muted).size(12.0));
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if ui.add(egui::Button::new(RichText::new("×").size(16.0)).frame(false)).on_hover_text(tr!("Fermer le volet")).clicked() {
                        self.s.details = false;
                    }
                });
            });
            if let Some(g) = self.ghosts.iter().find(|g| g.key == pr.key) {
                ui.add_space(4.0);
                Frame::new().fill(p.live_bg).corner_radius(chasse::cr(8.0)).inner_margin(Margin::same(8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    icon_label(ui, Icon::Ghost, format!("{} — {}", g.kind.label(), g.reason), 12.5, p.live);
                });
            }
            ui.add_space(8.0);
            // actions rapides
            ui.horizontal_wrapped(|ui| {
                if pr.window.is_some() && ui.button(tr!("Basculer")).on_hover_text(tr!("Entrée")).clicked() {
                    acts.push(Action::Focus(pr.key));
                }
                if ui.add(egui::Button::new(RichText::new(tr!("Terminer")).color(Color32::WHITE)).fill(p.del)).on_hover_text(tr!("Suppr")).clicked() {
                    acts.push(Action::Kill(vec![pr.key], false));
                }
                if ui.button(tr!("Arbre")).on_hover_text(tr!("Terminer avec ses descendants (Maj+Suppr)")).clicked() {
                    acts.push(Action::Kill(vec![pr.key], true));
                }
                if ui.button(if pr.suspended { tr!("Reprendre") } else { tr!("Suspendre") }).clicked() {
                    acts.push(Action::Suspend(vec![pr.key], !pr.suspended));
                }
                if pr.path.is_some() && icons::button(ui, Icon::Folder, 28.0, Look::tool(&p), tr!("Ouvrir l’emplacement (Ctrl+E)")).clicked() {
                    acts.push(Action::OpenLocation(pr.key));
                }
            });
            ui.add_space(10.0);
            let (hc, hm) = self.phist.get(&pr.key).cloned().unwrap_or_default();
            let axe = Axe::de(self);
            let card = |ui: &mut Ui, title: &str, val: String, h: &Hist, max: f32, color: Color32| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(12.0).color(p.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(val).size(12.5).strong()));
                });
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                ui.painter().rect_filled(r, chasse::cr(6.0), p.code);
                graph(ui, r.shrink(2.0), &axe, h, max, color, true);
                ui.add_space(4.0);
            };
            card(ui, tr!("Processeur"), pct(pr.cpu), &hc, hc.max().max(5.0), p.accent);
            card(ui, tr!("Mémoire (privée)"), human_bytes(pr.mem), &hm, hm.max().max(1.0) * 1.15, p.add);
            self.draw_pourquoi(ui, &pr, &mut acts);
            egui::Grid::new("kv").num_columns(2).spacing(vec2(12.0, 5.0)).show(ui, |ui| {
                let kv = |ui: &mut Ui, k: &str, v: String| {
                    ui.label(RichText::new(k).color(p.muted).size(12.0));
                    ui.label(RichText::new(v).size(12.0));
                    ui.end_row();
                };
                kv(ui, tr!("Statut"), if pr.fige { tr!("Ne répond pas").into() } else if pr.suspended { tr!("Suspendu").into() } else if pr.window.is_some() { tr!("App (fenêtre)").into() } else { tr!("Arrière-plan").into() });
                if let Some(w) = &pr.window {
                    kv(ui, tr!("Fenêtre"), w.to_string());
                }
                kv(ui, tr!("Lancé il y a"), hunter::human_idle(pr.age_secs));
                kv(ui, tr!("Inactif depuis"), if pr.idle_secs < 2.0 { tr!("actif").into() } else { hunter::idle_text(&pr) });
                kv(ui, tr!("Mémoire engagée"), human_bytes(pr.commit));
                kv(ui, tr!("Plage de travail"), human_bytes(pr.ws));
                if pr.gpu_mem > 0 || pr.gpu > 0.0 {
                    kv(ui, tr!("GPU"), format!("{} · {} {}", pct(pr.gpu), human_bytes(pr.gpu_mem), if pr.gpu_part >= 64 << 20 { tr!("+ {s} en RAM", s = human_bytes(pr.gpu_part)) } else { String::new() }));
                }
                kv(ui, tr!("E/S"), human_rate(pr.disk));
                kv(ui, "Threads / handles", format!("{} / {}", pr.threads, fmt_int(pr.handles as u64)));
                kv(ui, tr!("Priorité"), Prio::from_base(pr.base_prio).label().into());
                kv(ui, "Session", pr.session.to_string());
            });
            if !pr.ports.is_empty() {
                section(ui, &p, tr!("Ports ouverts"));
                ui.horizontal_wrapped(|ui| {
                    for x in pr.ports.iter() {
                        let txt = format!("{} {}{}", if x.tcp { "TCP" } else { "UDP" }, x.port, if x.local_only { " (local)" } else { "" });
                        let r = ui.add(egui::Button::new(RichText::new(txt).monospace().size(11.5)).small());
                        if x.tcp && r.on_hover_text(tr!("Ouvrir http://localhost:port")).clicked() {
                            let _ = std::process::Command::new("explorer.exe").arg(format!("http://localhost:{}", x.port)).spawn();
                        }
                    }
                });
            }
            if let Some(path) = &pr.path {
                section(ui, &p, tr!("Chemin"));
                if ui.add(egui::Label::new(RichText::new(&**path).size(11.5).color(p.accent)).sense(Sense::click())).on_hover_text(tr!("Ouvrir l’emplacement")).clicked() {
                    acts.push(Action::OpenLocation(pr.key));
                }
            }
            if let Some(cmd) = &pr.cmd {
                section(ui, &p, tr!("Ligne de commande"));
                let mut c = cmd.to_string();
                ui.add(egui::TextEdit::multiline(&mut c).font(FontId::monospace(11.0)).desired_rows(2).desired_width(f32::INFINITY));
            }
        });
        self.actions.extend(acts);
    }

    // ---------- Performances ----------
    fn draw_perf(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let Some(snap) = self.snap.clone() else { return };
        let t = &snap.totals;
        let axe = Axe::de(self);
        let mut acts = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(20, 16)).show(ui, |ui| {
                let w = ui.available_width();
                let cols = if w > 900.0 { 2 } else { 1 };
                let cw = (w - 16.0 * (cols as f32 - 1.0)) / cols as f32;
                let disk_max = self.hist.disk.max().max(1024.0 * 1024.0) * 1.15;
                let net_max = self.hist.net.max().max(256.0 * 1024.0) * 1.15;
                use crate::qol::Metric;
                let metric_of = |t: &str| [(tr!("Processeur"), Metric::Cpu), (tr!("Mémoire"), Metric::Mem), (tr!("GPU"), Metric::Gpu), (tr!("Disque"), Metric::Disk)].into_iter().find(|(n, _)| *n == t).map(|(_, m)| m);
                let mut pin: Option<(Metric, usize)> = None;
                let cards: Vec<(&str, String, String, &Hist, f32, Color32)> = vec![
                    (tr!("Processeur"), pct(t.cpu), format!("{} · {}", tr!("{n} cœurs logiques", n = snap.ncpu), tr!("{n} threads", n = fmt_int(t.threads as u64))), &self.hist.cpu, 100.0, p.accent),
                    (
                        tr!("Mémoire"),
                        format!("{} / {}", human_bytes(t.mem_used), human_bytes(t.mem_total)),
                        format!(
                            "{}{}",
                            tr!("engagée {c} / {l}", c = human_bytes(t.commit), l = human_bytes(t.commit_limit)),
                            t.standby.map(|s| format!(" · {}", tr!("en veille {s}", s = human_bytes(s)))).unwrap_or_default()
                        ),
                        &self.hist.mem,
                        100.0,
                        p.add,
                    ),
                    (
                        tr!("GPU"),
                        if self.s.gpu { pct(t.gpu) } else { tr!("désactivé").into() },
                        if t.vram_total > 0 || !self.s.gpu { String::new() } else { human_bytes(t.gpu_mem) },
                        &self.hist.gpu,
                        100.0,
                        p.live,
                    ),
                    (tr!("Disque"), human_rate(t.disk_read + t.disk_write), tr!("lecture {r} · écriture {w}", r = human_rate(t.disk_read), w = human_rate(t.disk_write)), &self.hist.disk, disk_max, p.del),
                    (tr!("Réseau"), human_rate(t.net_rx + t.net_tx), tr!("reçu {r} · envoyé {s}", r = human_rate(t.net_rx), s = human_rate(t.net_tx)), &self.hist.net, net_max, p.accent),
                ];
                // mémoire vidéo : deux courbes à la même échelle, celle de la carte
                let go = |b: u64| (b as f64 / (1u64 << 30) as f64) as f32;
                let mut cards = cards;
                if self.s.gpu && t.vram_total > 0 {
                    let sous = if t.vram_deborde() { tr!("pleine · {s} en RAM", s = human_bytes(t.vram_part)) } else { tr!("{s} en RAM", s = human_bytes(t.vram_part)) };
                    cards.insert(3, (tr!("Mémoire vidéo"), format!("{} / {}", human_bytes(t.vram), human_bytes(t.vram_total)), sous, &self.hist.vram, go(t.vram_total), p.accent));
                }
                let mut it = cards.into_iter().peekable();
                while it.peek().is_some() {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        for _ in 0..cols {
                            let Some((title, big, small, h, max, color)) = it.next() else { break };
                            ui.allocate_ui_with_layout(vec2(cw, 210.0), Layout::top_down(Align::Min), |ui| {
                                Frame::new().fill(p.side).stroke(Stroke::new(1.0, p.border)).corner_radius(chasse::cr(10.0)).inner_margin(Margin::same(14)).show(ui, |ui| {
                                    ui.set_width(cw - 30.0);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(title).size(15.0).strong());
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(big).size(15.0).color(color).strong()));
                                    });
                                    let video = title == tr!("Mémoire vidéo");
                                    ui.label(RichText::new(small).size(11.5).color(if video && t.vram_deborde() { p.live } else { p.muted }));
                                    let metric = metric_of(title);
                                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 120.0), if metric.is_some() { Sense::click() } else { Sense::hover() });
                                    ui.painter().rect_filled(r, chasse::cr(6.0), p.code);
                                    for i in 1..4 {
                                        let y = r.top() + r.height() * i as f32 / 4.0;
                                        ui.painter().line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, p.border.gamma_multiply(0.5)));
                                    }
                                    graph(ui, r.shrink(2.0), &axe, h, max, color, true);
                                    if video {
                                        graph(ui, r.shrink(2.0), &axe, &self.hist.vram_part, max, p.live, false);
                                    }
                                    // V4 : survol = les 5 coupables de cet instant ; clic = épingler
                                    if let Some(m) = metric {
                                        let pinned = self.bb_pin.filter(|(pm, _)| *pm == m).map(|(_, i)| i);
                                        let hover_i = resp.hover_pos().and_then(|pos| axe.indice(r.shrink(2.0), pos.x));
                                        for i in [pinned, hover_i].into_iter().flatten() {
                                            let x = axe.x(r.shrink(2.0), i);
                                            ui.painter().line_segment([pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(1.0, p.text.gamma_multiply(0.5)));
                                        }
                                        if let Some(i) = hover_i {
                                            if let Some(mo) = self.blackbox.get(i) {
                                                let list = mo.list(m).to_vec();
                                                let ago = mo.at.elapsed().as_secs();
                                                resp.clone().on_hover_ui_at_pointer(|ui| {
                                                    ui.label(RichText::new(tr!("il y a {s} s", s = ago)).size(11.5).color(p.muted));
                                                    for c in &list {
                                                        ui.label(format!("{}  {}", c.name, fmt_metric(m, c.value)));
                                                    }
                                                    if list.is_empty() {
                                                        ui.label(RichText::new(tr!("rien de notable")).color(p.muted));
                                                    }
                                                });
                                            }
                                            if resp.clicked() {
                                                pin = Some((m, i));
                                            }
                                        }
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(crate::surveillance::duree(axe.duree as u64)).size(10.5).color(p.muted));
                                        if video {
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.label(RichText::new(tr!("partagée")).size(10.5).color(p.live));
                                                ui.label(RichText::new(tr!("dédiée")).size(10.5).color(p.accent));
                                            });
                                        }
                                    });
                                });
                            });
                        }
                    });
                    ui.add_space(12.0);
                }
                if let Some(pn) = pin {
                    self.bb_pin = if self.bb_pin == Some(pn) { None } else { Some(pn) };
                }
                // V4 : boîte noire épinglée
                if let Some((m, i)) = self.bb_pin {
                    if let Some(mo) = self.blackbox.get(i).cloned() {
                        Frame::new().fill(p.live_bg).corner_radius(chasse::cr(10.0)).inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                icons::paint(ui.painter(), ir, Icon::Clock, p.live);
                                let what = match m {
                                    Metric::Cpu => tr!("processeur"),
                                    Metric::Mem => tr!("mémoire"),
                                    Metric::Gpu => tr!("GPU"),
                                    Metric::Disk => tr!("disque"),
                                };
                                ui.label(RichText::new(tr!("Boîte noire · {what} · il y a {s} s", what = what, s = mo.at.elapsed().as_secs())).strong().color(p.live));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if icons::button(ui, Icon::Close, 24.0, Look::tool(&p), tr!("Fermer")).clicked() {
                                        self.bb_pin = None;
                                    }
                                });
                            });
                            for c in mo.list(m) {
                                ui.horizontal(|ui| {
                                    let alive = self.proc(c.key).is_some();
                                    if alive {
                                        if ui.link(&c.name).clicked() {
                                            acts.push(Action::Select(c.key));
                                        }
                                    } else {
                                        ui.label(RichText::new(tr!("{x} (terminé depuis)", x = c.name)).color(p.muted));
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(fmt_metric(m, c.value)).color(p.muted)));
                                });
                            }
                        });
                        ui.add_space(12.0);
                    }
                }
                // plus gros consommateurs : le top 5 de la dernière mesure (déjà calculé par la boîte noire)
                if let Some(mo) = self.blackbox.back().cloned() {
                    ui.columns(2, |c| {
                        for (col, title, m) in [(0usize, tr!("Plus gros en mémoire"), Metric::Mem), (1, tr!("Plus gros en processeur"), Metric::Cpu)] {
                            let ui = &mut c[col];
                            section(ui, &p, title);
                            for cu in mo.list(m) {
                                ui.horizontal(|ui| {
                                    if ui.link(&cu.name).clicked() {
                                        acts.push(Action::Select(cu.key));
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(fmt_metric(m, cu.value)).color(p.muted)));
                                });
                            }
                        }
                    });
                }
            });
        });
        self.actions.extend(acts);
    }

    // ---------- Modales ----------
    fn draw_confirm(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let ctx = ui.ctx().clone();
        let mut answer = None;
        let mut quitter = false;
        match &self.confirm {
            None => return,
            Some(Confirm::Kill { keys, tree, names }) => {
                let (tree, names) = (*tree, names.clone());
                let title = if tree { tr!("Terminer l’arborescence ?") } else { tr!("Terminer ?") };
                egui::Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(&names);
                    ui.label(
                        RichText::new(if tree { tr!("Avec ses descendants. Le travail non enregistré sera perdu.") } else { tr!("Le travail non enregistré sera perdu.") })
                            .color(p.muted)
                            .size(12.0),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new(tr!("Terminer   Entrée")).color(Color32::WHITE).strong()).fill(p.del)).clicked() {
                            answer = Some(true);
                        }
                        if ui.button(tr!("Annuler   Échap")).clicked() {
                            answer = Some(false);
                        }
                        let mut ask = self.s.confirm_kill;
                        if ui.checkbox(&mut ask, tr!("Toujours demander")).changed() {
                            self.s.confirm_kill = ask;
                        }
                    });
                });
                let _ = keys;
            }
            Some(Confirm::Suspend { keys, names }) => {
                egui::Window::new(tr!("Suspendre {n} processus ?|Suspendre {n} processus ?", n = keys.len())).id(egui::Id::new("suspendre")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(names);
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new(tr!("Suspendre   Entrée")).color(p.on_accent).strong()).fill(p.accent)).clicked() {
                            answer = Some(true);
                        }
                        if ui.button(tr!("Annuler   Échap")).clicked() {
                            answer = Some(false);
                        }
                    });
                });
            }
            Some(Confirm::Explorateur) => {
                egui::Window::new(tr!("Redémarrer l’Explorateur ?")).id(egui::Id::new("explorateur")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(tr!("Ses fenêtres se ferment, les copies en cours s’arrêtent."));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new(tr!("Redémarrer   Entrée")).color(p.on_accent).strong()).fill(p.accent)).clicked() {
                            answer = Some(true);
                        }
                        if ui.button(tr!("Annuler   Échap")).clicked() {
                            answer = Some(false);
                        }
                    });
                });
            }
            Some(Confirm::Quitter) => {
                let pj = self.projets_endormis();
                egui::Window::new(tr!("{n} projet endormi|{n} projets endormis", n = pj.len())).id(egui::Id::new("quitter")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label(pj.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", "));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new(tr!("Réveiller et fermer   Entrée")).color(p.on_accent).strong()).fill(p.accent)).clicked() {
                            answer = Some(true);
                        }
                        if ui.button(tr!("Fermer")).clicked() {
                            quitter = true;
                        }
                        if ui.button(tr!("Annuler   Échap")).clicked() {
                            answer = Some(false);
                        }
                    });
                });
            }
            Some(Confirm::Clean(keys)) => {
                // Règle de sûreté : le chasseur ne termine rien sans ce « oui » (toujours demandé)
                let ghosts: Vec<crate::hunter::Ghost> = self.ghosts.iter().filter(|g| keys.contains(&g.key)).cloned().collect();
                let ram: u64 = ghosts.iter().map(|g| g.ram).sum();
                let n: usize = ghosts.iter().map(|g| g.count.max(1)).sum();
                egui::Window::new(tr!("Nettoyer ?")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
                    ui.set_width(420.0);
                    if ghosts.is_empty() {
                        ui.label(RichText::new(tr!("Ces fantômes ont déjà disparu.")).color(p.muted));
                    }
                    for g in ghosts.iter().take(8) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&g.name).strong());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(chasse::mo(g.ram)).color(p.muted)));
                        });
                    }
                    if ghosts.len() > 8 {
                        ui.label(RichText::new(tr!("et {n} autre(s)|et {n} autre(s)", n = ghosts.len() - 8)).color(p.muted));
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr!("{n} processus · {s}|{n} processus · {s}", n = n, s = human_bytes(ram))).color(p.muted).size(12.0));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let ok = ui.add_enabled(!ghosts.is_empty(), egui::Button::new(RichText::new(tr!("Nettoyer   Entrée")).color(Color32::WHITE).strong()).fill(p.del));
                        if ok.clicked() {
                            answer = Some(true);
                        }
                        if ui.button(tr!("Annuler   Échap")).clicked() {
                            answer = Some(false);
                        }
                    });
                });
            }
            Some(Confirm::Game) => {
                let safe = self.safe_ghosts();
                let safe_ram: u64 = safe.iter().map(|g| g.ram).sum();
                let trim = self.trim_candidates();
                let trim_ws: u64 = trim.iter().filter_map(|k| self.proc(*k)).map(|p| p.ws).sum();
                let plan = self.plan();
                egui::Window::new(tr!("Lancer le mode jeu ?")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
                    ui.set_width(420.0);
                    let mut rien = true;
                    if self.s.game_kill && !safe.is_empty() {
                        rien = false;
                        ui.label(RichText::new(tr!("Terminer {n} fantômes sûrs · {s}|Terminer {n} fantômes sûrs · {s}", n = safe.len(), s = human_bytes(safe_ram))).strong());
                        let names: Vec<String> = safe.iter().take(5).map(|g| g.name.clone()).collect();
                        ui.label(RichText::new(names.join(", ")).color(p.muted).size(11.5));
                    }
                    if self.s.game_trim && !trim.is_empty() {
                        rien = false;
                        ui.label(tr!("Mettre en veille {n} processus · jusqu’à {s}|Mettre en veille {n} processus · jusqu’à {s}", n = trim.len(), s = human_bytes(trim_ws)));
                    }
                    if self.s.game_purge && self.elevated {
                        rien = false;
                        ui.label(tr!("Vider le cache"));
                    }
                    if self.s.game_power && plan.as_ref().is_some_and(|(_, max)| !max) {
                        rien = false;
                        ui.label(tr!("Plan « Performances élevées »"));
                    }
                    if rien {
                        ui.label(RichText::new(tr!("Rien à faire")).color(p.muted));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new(tr!("Lancer   Entrée")).color(p.on_accent).strong()).fill(p.accent)).clicked() {
                            answer = Some(true);
                        }
                        if ui.button(tr!("Annuler   Échap")).clicked() {
                            answer = Some(false);
                        }
                    });
                });
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = Some(false);
        }
        // une touche restée enfoncée (Entrée dans la palette, un peu longue) ne valide rien
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. }))) {
            answer = Some(true);
        }
        if quitter {
            self.confirm = None;
            self.quitter = true;
            return;
        }
        match (answer, self.confirm.take()) {
            (Some(true), Some(Confirm::Suspend { keys, .. })) => self.actions.push(Action::SuspendNow(keys, true)),
            (Some(true), Some(Confirm::Quitter)) => {
                for pj in self.projets_endormis() {
                    self.reveiller_projet(&pj.dir);
                }
                self.quitter = true;
            }
            (Some(true), Some(Confirm::Kill { keys, tree, .. })) => self.actions.push(Action::KillNow(keys, tree)),
            (Some(true), Some(Confirm::Clean(keys))) => {
                let vivants: Vec<Key> = keys.into_iter().filter(|k| self.ghosts.iter().any(|g| g.key == *k)).collect();
                if !vivants.is_empty() {
                    self.actions.push(Action::CleanNow(vivants));
                }
            }
            (Some(true), Some(Confirm::Game)) => self.run_game_mode(),
            (Some(true), Some(Confirm::Explorateur)) => self.spawn_job(crate::travail::Travail::Explorateur),
            (Some(false), _) => {}
            (None, c) => self.confirm = c,
            (Some(true), None) => {}
        }
    }

    /// Fenêtre « Apparence » : thème, fond, opacité du verre, accent (socle).
    fn draw_apparence(&mut self, ui: &mut Ui) {
        if !self.apparence_ouverte {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut open = true;
        // deux colonnes (fond | texte, disposition, nuit, thèmes) : une seule dépasse la fenêtre
        let l = 380.0 * self.k();
        let p = self.pal;
        egui::Window::new(tr!("Apparence")).open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
            ui.set_max_width(2.0 * l + 24.0);
            self.maj.bloc(ui, &p);
            ui.separator();
            ui.horizontal_top(|ui| {
                let a = ui.vertical(|ui| {
                    ui.set_width(l);
                    self.hab.reglages_fond(ui)
                });
                ui.separator();
                let b = ui.vertical(|ui| {
                    ui.set_width(l);
                    self.hab.reglages_perso(ui)
                });
                if a.inner | b.inner {
                    self.pal = *self.hab.palette();
                }
            });
        });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.apparence_ouverte = false;
        }
    }

    /// « Nom (touches) », ou le nom seul si le raccourci est effacé.
    fn bulle(&self, nom: &str, id: &str) -> String {
        match self.touches(id) {
            k if k.is_empty() => nom.to_string(),
            k => format!("{nom} ({k})"),
        }
    }

    /// Touches en vigueur d'un raccourci réglable (texte affiché), vide s'il n'y en a pas.
    pub fn touches(&self, id: &str) -> String {
        self.rac.iter().find(|e| e.id == id).and_then(|e| e.raccourci).map_or(String::new(), |r| socle::i18n::keys(&r.texte()))
    }

    /// Fenêtre « Raccourcis » : éditeur du socle (capture des touches, conflits signalés).
    fn draw_raccourcis(&mut self, ui: &mut Ui) {
        if !self.raccourcis_ouverts {
            return;
        }
        let ctx = ui.ctx().clone();
        let p = self.pal;
        let mut open = true;
        egui::Window::new(tr!("Raccourcis")).open(&mut open).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(&ctx, |ui| {
            if let Some(i) = socle::ui::raccourcis::editeur(ui, &p, egui::Id::unique("vigie-rac"), "Lookout", &mut self.rac) {
                let e = &self.rac[i];
                if e.raccourci == e.defaut {
                    self.s.raccourcis.remove(&e.id);
                } else {
                    self.s.raccourcis.insert(e.id.clone(), e.raccourci.map(|r| r.texte()));
                }
                self.s.save();
            }
        });
        if !open {
            self.raccourcis_ouverts = false;
        }
    }

    fn draw_help(&mut self, ui: &mut Ui) {
        if !self.help {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut open = true;
        let muted = self.pal.muted;
        egui::Window::new(tr!("Raccourcis clavier")).open(&mut open).collapsible(false).resizable(false).show(&ctx, |ui| {
            // « À propos » : versions de Vigie et du socle compilé dedans
            ui.label(RichText::new(format!("Lookout {} · socle {}", env!("CARGO_PKG_VERSION"), socle::VERSION)).size(11.5).color(muted));
            ui.add_space(4.0);
            egui::Grid::new("keys").num_columns(2).spacing(vec2(24.0, 4.0)).show(ui, |ui| {
                for (k, v) in [
                    (tr!("Ctrl+K (ou Ctrl+P)"), tr!("Palette de commandes")),
                    (tr!("Ctrl+F ou taper"), tr!("Rechercher, floue (nom, PID, :port…) ; Tab complète, ↓ suggestions")),
                    (tr!("cpu>10  ram>500  projet:x"), tr!("Filtrer la liste")),
                    (tr!("Ctrl+K puis >"), tr!("Exécuter un programme")),
                    ("Ctrl+1 / 2 / 3 / 4 / 5 / 6", tr!("Processus / Chasseur / Performances / Démarrage / Surveillance / Ports (aussi Ctrl+Maj+P / F / G / D)")),
                    (tr!("↑ ↓ PgPréc PgSuiv Début Fin"), tr!("Naviguer (Maj : étendre la sélection)")),
                    ("← →", tr!("Replier / déplier (arbre)")),
                    (&*self.touches("tree"), tr!("Arbre / liste à plat")),
                    (tr!("Entrée"), tr!("Basculer vers la fenêtre du processus")),
                    (tr!("Suppr / Maj+Suppr"), tr!("Terminer / terminer l’arborescence")),
                    (tr!("Espace"), tr!("Suspendre / reprendre")),
                    ("Ctrl+E", tr!("Ouvrir l’emplacement")),
                    (tr!("Ctrl+C / Ctrl+Maj+C"), tr!("Copier nom et PID / chemin")),
                    ("Ctrl+A", tr!("Tout sélectionner")),
                    (&*self.touches("game"), tr!("Mode avant de jouer")),
                    (&*self.touches("sample"), tr!("Mesurer maintenant")),
                    (tr!("Échap"), tr!("Effacer la recherche / la sélection")),
                    (tr!("Souris sur la liste"), tr!("L’ordre se fige pour viser sans que ça bouge")),
                ] {
                    ui.label(RichText::new(k).monospace().strong());
                    ui.label(v);
                    ui.end_row();
                }
            });
        });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.help = false;
        }
    }

    /// Commandes de la palette Ctrl+K (construites seulement quand elle est ouverte).
    /// L'id encode l'action : `view:hunter`, `goto:1234:133…`, `killname:node.exe`…
    fn palette_commands(&self) -> Vec<Command> {
        let mut v = vec![
            Command::new("game", tr!("Mode avant de jouer")).group(tr!("Jeu")).keys(self.touches("game")).icon(Icon::Gamepad),
            Command::new("clean_safe", tr!("Nettoyer les fantômes sûrs")).group(tr!("Chasseur")).icon(Icon::Broom).enabled(!self.safe_ghosts().is_empty()),
            Command::new("trim_bg", tr!("Mettre en veille les apps en arrière-plan")).group(tr!("Mémoire")).icon(Icon::Sleep),
            Command::new("view:procs", tr!("Vue Processus")).group(tr!("Vue")).keys("Ctrl+1").icon(Icon::ListView),
            Command::new("view:hunter", tr!("Vue Chasseur de RAM")).group(tr!("Vue")).keys("Ctrl+2").icon(Icon::Ghost),
            Command::new("view:perf", tr!("Vue Performances")).group(tr!("Vue")).keys("Ctrl+3").icon(Icon::Chart),
            Command::new("view:startup", tr!("Vue Démarrage")).group(tr!("Vue")).keys("Ctrl+4").icon(Icon::Power),
            Command::new("view:watch", tr!("Vue Surveillance")).group(tr!("Vue")).keys("Ctrl+5").icon(Icon::Eye),
            Command::new("view:ports", tr!("Vue Ports")).group(tr!("Vue")).keys("Ctrl+6").icon(Icon::Link),
            Command::new("groupe", if self.s.par_appli { tr!("Ne plus regrouper par programme") } else { tr!("Regrouper par programme") }).group(tr!("Vue")).icon(Icon::Grid),
            Command::new("replier", if self.tout_replie() { tr!("Tout déplier") } else { tr!("Tout replier") }).group(tr!("Vue")).icon(Icon::Tree).enabled(self.s.tree || self.s.par_appli),
            Command::new("tree", tr!("Arbre / liste à plat")).group(tr!("Vue")).keys(self.touches("tree")).icon(Icon::Tree),
            Command::new("theme", tr!("Basculer clair / sombre")).group(tr!("Vue")).icon(if self.hab.sombre() { Icon::Sun } else { Icon::Moon }),
            Command::new("sample", tr!("Mesurer maintenant")).group(tr!("Système")).keys(self.touches("sample")).icon(Icon::Refresh),
            Command::new("run", tr!("Exécuter…")).group(tr!("Système")).keys(">").icon(Icon::Terminal),
            Command::new("explorateur", tr!("Redémarrer l’Explorateur")).group(tr!("Système")).icon(Icon::Refresh),
            Command::new("devant", if self.s.devant { tr!("Ne plus rester devant") } else { tr!("Toujours devant") }).group(tr!("Système")).icon(Icon::Pin),
            Command::new("taskmgr", if self.taskmgr { tr!("Rendre Ctrl+Maj+Échap au Gestionnaire Windows") } else { tr!("Remplacer le Gestionnaire des tâches") }).group(tr!("Système")).icon(Icon::Settings),
            Command::new("help", tr!("Raccourcis clavier")).group(tr!("Aide")).keys("F1").icon(Icon::Keyboard),
            Command::new("raccourcis", tr!("Modifier les raccourcis")).group(tr!("Aide")).icon(Icon::Keyboard),
        ];
        if self.taskmgr {
            v.push(Command::new("taskmgr_windows", tr!("Ouvrir le Gestionnaire de Windows")).group(tr!("Système")).icon(Icon::Open));
        }
        if !self.a_reveiller.is_empty() {
            v.insert(0, Command::new("tout_reveiller", tr!("Tout réveiller · {n} processus|Tout réveiller · {n} processus", n = self.a_reveiller.len())).group(tr!("Projets")).icon(Icon::Bolt));
        }
        if let Some(l) = self.palette.query().trim().strip_prefix('>').map(str::trim).filter(|l| !l.is_empty()) {
            v.insert(0, Command::new("run_now", format!("> {l}")).group(tr!("Exécuter")).keys(tr!("Entrée")).icon(Icon::Terminal));
        }
        if self.game_active {
            v.insert(0, Command::new("game_exit", tr!("Quitter le mode jeu")).group(tr!("Jeu")).icon(Icon::Gamepad));
        }
        if !self.elevated {
            v.push(Command::new("elevate", tr!("Relancer en administrateur")).group(tr!("Système")).icon(Icon::Shield));
        }
        if self.taskmgr_stale {
            v.insert(0, Command::new("taskmgr_update", tr!("Mettre à jour la copie du Gestionnaire (Program Files, admin)")).group(tr!("Système")).icon(Icon::Shield));
        }
        // V2 : projets en cours
        for pr in &self.projects {
            if pr.asleep() {
                v.push(Command::new(format!("wake:{}", pr.dir), tr!("Réveiller le projet {x}", x = pr.name)).group(tr!("Projets")).icon(Icon::Bolt));
            } else {
                v.push(
                    Command::new(format!("sleep:{}", pr.dir), tr!("Endormir le projet {x} · {n} processus, {s}|Endormir le projet {x} · {n} processus, {s}", x = pr.name, n = pr.keys.len(), s = human_bytes(pr.ram)))
                        .group(tr!("Projets"))
                        .icon(Icon::Sleep),
                );
            }
        }
        // processus correspondant à la saisie : « Aller à » et « Terminer tous les … »
        let q = self.palette.query().trim().to_lowercase();
        // V1 : « :3000 » → terminer ce qui écoute sur ce port (Entrée, ou Suppr directement)
        if let (Some(port), Some(snap)) = (port_query(&q), &self.snap) {
            let owners: Vec<&Proc> = snap.procs.iter().filter(|x| x.ports.iter().any(|pp| pp.tcp && pp.port == port)).collect();
            if owners.is_empty() {
                v.insert(0, Command::new(format!("port:{port}"), tr!("Rien n’écoute sur :{port}", port = port)).group(tr!("Port")).icon(Icon::Info).enabled(false));
            } else {
                let who: Vec<String> = owners.iter().take(2).map(|x| format!("{} ({})", x.name, x.key.pid)).collect();
                let ram: u64 = owners.iter().map(|x| x.mem).sum();
                v.insert(
                    0,
                    Command::new(format!("port:{port}"), tr!(":{port} — terminer {who} · {s}", port = port, who = who.join(", "), s = human_bytes(ram)))
                        .group(tr!("Port"))
                        .keys(tr!("Suppr"))
                        .icon(Icon::Close),
                );
            }
        }
        if let Some(snap) = &self.snap {
            if q.len() >= 2 && !q.starts_with(':') {
                let mut ps: Vec<&Proc> = snap.procs.iter().filter(|x| socle::fuzzy::score(&x.name, &q).is_some() || x.key.pid.to_string() == q).collect();
                ps.sort_by(|a, b| b.mem.cmp(&a.mem));
                for pr in ps.iter().take(6) {
                    v.push(
                        Command::new(format!("goto:{}:{}", pr.key.pid, pr.key.ctime), tr!("Aller à {x} ({pid}) · {s}", x = pr.name, pid = pr.key.pid, s = human_bytes(pr.mem)))
                            .group(tr!("Processus"))
                            .icon(Icon::ArrowRight),
                    );
                }
                let mut names: Vec<&str> = ps.iter().map(|p| &*p.name).collect();
                names.sort();
                names.dedup();
                for n in names.into_iter().take(2) {
                    let count = snap.procs.iter().filter(|x| &*x.name == n).count();
                    v.push(Command::new(format!("killname:{n}"), tr!("Terminer tous les « {x} » ({c})", x = n, c = count)).group(tr!("Processus")).icon(Icon::Close));
                }
            }
        }
        v.extend(self.hab.commandes());
        v.extend(socle::i18n::commands());
        v
    }

    fn run_command(&mut self, id: &str) {
        let ctx = self.ctx.clone();
        match self.hab.executer(&ctx, id) {
            Some(socle::theme::Retour::OuvrirApparence) => {
                self.apparence_ouverte = true;
                return;
            }
            Some(socle::theme::Retour::Fait) => {
                self.pal = *self.hab.palette();
                return;
            }
            None => {}
        }
        if let Some(code) = socle::i18n::run_command(id) {
            self.s.langue = code.into();
            self.s.save();
            return;
        }
        let a = match id {
            "game" => Action::GameMode,
            "game_exit" => Action::GameExit,
            "clean_safe" => Action::Clean(self.safe_ghosts().iter().map(|g| g.key).collect()),
            "trim_bg" => Action::Trim(self.trim_candidates()),
            "view:procs" => Action::SetView(View::Procs),
            "view:hunter" => Action::SetView(View::Hunter),
            "view:perf" => Action::SetView(View::Perf),
            "view:startup" => Action::SetView(View::Startup),
            "view:watch" => Action::SetView(View::Watch),
            "view:ports" => Action::SetView(View::Ports),
            "replier" => {
                self.replier_tout(!self.tout_replie());
                self.s.view = View::Procs;
                return;
            }
            "groupe" => {
                self.s.par_appli = !self.s.par_appli;
                self.s.view = View::Procs;
                self.rows_dirty = true;
                return;
            }
            "tree" => {
                // depuis les groupes, Ctrl+T revient d'abord à la vue d'avant
                if !std::mem::take(&mut self.s.par_appli) {
                    self.s.tree = !self.s.tree;
                }
                self.rows_dirty = true;
                return;
            }
            "theme" => {
                let d = !self.hab.sombre();
                self.set_dark(d);
                return;
            }
            "sample" => Action::SampleNow,
            "taskmgr" => Action::TaskmgrToggle,
            "taskmgr_update" => Action::TaskmgrUpdate,
            "taskmgr_windows" => Action::GestionnaireWindows,
            "explorateur" => Action::Explorateur,
            "tout_reveiller" => Action::ToutReveiller,
            "devant" => {
                self.s.devant = !self.s.devant;
                return;
            }
            "run" => {
                self.palette.open_with(">");
                return;
            }
            "help" => {
                self.help = true;
                return;
            }
            "raccourcis" => {
                self.raccourcis_ouverts = true;
                return;
            }
            "elevate" => Action::Elevate,
            _ => {
                if let Some(port) = id.strip_prefix("port:").and_then(|x| x.parse().ok()) {
                    self.actions.push(Action::KillPort(port));
                } else if let Some(dir) = id.strip_prefix("sleep:") {
                    self.actions.push(Action::SleepProject(dir.to_string()));
                } else if let Some(dir) = id.strip_prefix("wake:") {
                    self.actions.push(Action::WakeProject(dir.to_string()));
                } else if let Some(rest) = id.strip_prefix("goto:") {
                    let mut it = rest.split(':');
                    if let (Some(pid), Some(ct)) = (it.next().and_then(|x| x.parse().ok()), it.next().and_then(|x| x.parse().ok())) {
                        self.actions.push(Action::Select(Key { pid, ctime: ct }));
                    }
                } else if let Some(n) = id.strip_prefix("killname:") {
                    let keys: Vec<Key> = self.snap.as_ref().map(|s| s.procs.iter().filter(|x| &*x.name == n).map(|x| x.key).collect()).unwrap_or_default();
                    self.actions.push(Action::Kill(keys, true));
                }
                return;
            }
        };
        self.actions.push(a);
    }

    /// Palette de commandes Ctrl+K du socle (recherche floue, récents en tête).
    fn draw_palette(&mut self, ui: &mut Ui) {
        if !self.palette.is_open() {
            return;
        }
        let ctx = ui.ctx().clone();
        // V1 : « :3000 » puis Suppr = terminer tout de suite (avec confirmation selon le réglage)
        if let Some(port) = port_query(self.palette.query()) {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)) {
                self.palette.close();
                self.actions.push(Action::KillPort(port));
                return;
            }
        }
        let cmds = self.palette_commands();
        let p = self.pal;
        let saisie = self.palette.query().trim().trim_start_matches('>').trim().to_string();
        if let Some(id) = self.palette.show(&ctx, &p, &cmds) {
            // la ligne tapée n'est pas dans l'identifiant : il va dans les récents, sur le disque
            if id == "run_now" { self.actions.push(Action::Executer(saisie)) } else { self.run_command(&id) }
        }
    }

    // ---------- Clavier ----------
    pub fn handle_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers as M};
        // Ctrl+K (socle) ; Ctrl+P reste un alias
        if self.confirm.is_none() {
            // (Maj testée avant : consume ignore Maj et avalerait Ctrl+Maj+P)
            let ctrl_p_sans_maj = ctx.input(|i| {
                i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::P, pressed: true, modifiers, .. } if modifiers.command && !modifiers.shift))
            });
            if !self.palette.handle_shortcut(ctx) && ctrl_p_sans_maj && socle::keys::consume(ctx, egui::Modifiers::COMMAND, Key::P) {
                self.palette.open();
            }
        }
        if self.palette.is_open() || self.confirm.is_some() || self.raccourcis_ouverts {
            return;
        }
        // Ctrl+1…4 : touche physique (socle::keys), marche en AZERTY
        if let Some(n) = socle::keys::consume_ctrl_digit(ctx) {
            match n {
                1 => self.s.view = View::Procs,
                2 => self.s.view = View::Hunter,
                3 => self.s.view = View::Perf,
                4 => self.s.view = View::Startup,
                5 => self.s.view = View::Watch,
                6 => self.s.view = View::Ports,
                _ => {}
            }
        }
        let typing = ctx.memory(|m| m.focused().is_some()) && ctx.egui_wants_keyboard_input();
        // Ctrl+Maj+lettre (vues) passe avant les raccourcis réglables : consume ignore Maj
        let vues = ctx.input_mut(|i| [(Key::P, View::Procs), (Key::F, View::Hunter), (Key::G, View::Perf), (Key::D, View::Startup)].into_iter().find(|(k, _)| i.consume_key(M::COMMAND | M::SHIFT, *k)).map(|(_, v)| v));
        if let Some(v) = vues {
            self.s.view = v;
        }
        // raccourcis réglables (Ctrl+G, F5 partout ; Ctrl+T dans la liste, hors saisie)
        let appuyes: Vec<String> = self.rac.iter().filter(|e| (e.id != "tree" || (!typing && self.s.view == View::Procs)) && e.raccourci.is_some_and(|r| r.appuye(ctx))).map(|e| e.id.clone()).collect();
        for id in appuyes {
            self.run_command(&id);
        }
        let mut acts = Vec::new();
        ctx.input_mut(|i| {
            // Vues : Ctrl+Maj+lettre (plus haut, avant les raccourcis réglables).
            if i.consume_key(M::COMMAND, Key::F) {
                self.s.view = View::Procs;
                self.focus_search = true;
            }
            if i.consume_key(M::NONE, Key::F1) {
                self.help = !self.help;
            }
            if typing || self.s.view != View::Procs {
                return;
            }
            let page = 15;
            for (k, d) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1), (Key::PageDown, page), (Key::PageUp, -page), (Key::End, 100_000), (Key::Home, -100_000)] {
                if i.consume_key(M::NONE, k) {
                    self.move_cursor(d, false);
                }
                if i.consume_key(M::SHIFT, k) {
                    self.move_cursor(d, true);
                }
            }
            if let Some(c) = self.cursor.filter(|_| self.s.par_appli) {
                // ← depuis un processus : retour à la ligne du groupe
                if i.consume_key(M::NONE, Key::ArrowLeft) {
                    let g = self.groupes.iter().find(|(g, v)| **g == c || v.contains(&c)).map(|(g, _)| *g);
                    if let Some(g) = g {
                        self.groupes_ouverts.remove(&g);
                        self.cursor = Some(g);
                        self.selected = [g].into_iter().collect();
                        self.scroll_to_cursor = true;
                        self.rows_dirty = true;
                    }
                }
                if i.consume_key(M::NONE, Key::ArrowRight) && self.groupes.contains_key(&c) {
                    self.groupes_ouverts.insert(c);
                    self.rows_dirty = true;
                }
            } else if self.s.tree {
                if let Some(c) = self.cursor {
                    if i.consume_key(M::NONE, Key::ArrowLeft) {
                        let row = self.rows.iter().find(|r| self.snap.as_ref().map(|s| s.procs[r.idx].key == c).unwrap_or(false));
                        if row.map(|r| r.open).unwrap_or(false) {
                            self.collapsed.insert(c);
                        } else if let Some(par) = self.proc(c).and_then(|p| p.parent) {
                            self.cursor = Some(par);
                            self.selected = [par].into_iter().collect();
                            self.scroll_to_cursor = true;
                        }
                        self.rows_dirty = true;
                    }
                    if i.consume_key(M::NONE, Key::ArrowRight) {
                        self.collapsed.remove(&c);
                        self.rows_dirty = true;
                    }
                }
            }
            if i.consume_key(M::COMMAND, Key::A) {
                self.selected = self.row_keys().into_iter().collect();
            }
            let t = self.targets();
            if !t.is_empty() {
                if i.consume_key(M::SHIFT, Key::Delete) {
                    acts.push(Action::Kill(t.clone(), true));
                }
                if i.consume_key(M::NONE, Key::Delete) {
                    acts.push(Action::Kill(t.clone(), false));
                }
                if i.consume_key(M::NONE, Key::Space) {
                    let susp = self.proc(t[0]).map(|p| p.suspended).unwrap_or(false);
                    acts.push(Action::Suspend(t.clone(), !susp));
                }
                if i.consume_key(M::NONE, Key::Enter) {
                    acts.push(Action::Focus(t[0]));
                }
                if i.consume_key(M::COMMAND, Key::E) {
                    acts.push(Action::OpenLocation(t[0]));
                }
                if i.consume_key(M::COMMAND | M::SHIFT, Key::C) {
                    if let Some(path) = self.proc(t[0]).and_then(|p| p.path.clone()) {
                        acts.push(Action::Copy(path.to_string()));
                    }
                } else if i.consume_key(M::COMMAND, Key::C) {
                    let s: Vec<String> = t.iter().filter_map(|k| self.proc(*k)).map(|p| format!("{} ({})", p.name, p.key.pid)).collect();
                    acts.push(Action::Copy(s.join("\n")));
                }
            }
            if i.consume_key(M::NONE, Key::Escape) {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.rows_dirty = true;
                } else {
                    self.selected.clear();
                }
            }
            // taper des lettres = rechercher
            let mut typed = String::new();
            i.events.retain(|e| match e {
                egui::Event::Text(t) if t.chars().all(|c| !c.is_control()) && !t.trim().is_empty() => {
                    typed.push_str(t);
                    false
                }
                _ => true,
            });
            if !typed.is_empty() {
                self.filter.push_str(&typed);
                self.focus_search = true;
                self.rows_dirty = true;
            }
        });
        self.actions.extend(acts);
    }
}

impl App {
    // ---------- Démarrage ----------
    fn draw_startup(&mut self, ui: &mut Ui) {
        let p = self.pal;
        // lue hors du fil de la fenêtre : un accès disque par ligne, un lecteur réseau peut être coupé
        if self.startup.is_none() {
            if self.busy == 0 {
                self.spawn_job(crate::travail::Travail::ListeDemarrage);
            }
            return;
        }
        let list = self.startup.clone().unwrap_or_default();
        // RAM actuelle de chaque app (processus lancés depuis le même exe)
        // table calculée à la réception de la mesure (pas à chaque image)
        if self.startup_ram.is_empty() {
            if let Some(snap) = &self.snap {
                self.startup_ram = crate::startup::ram_table(&list, &snap.procs);
            }
        }
        let ram = self.startup_ram.clone();
        let mut acts = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(24, 18)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let on = list.iter().filter(|e| e.enabled).count();
                let running: u64 = list.iter().filter(|e| e.enabled).filter_map(|e| e.exe.as_ref().and_then(|x| ram.get(x))).map(|r| r.0).sum();
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(tr!("{n} / {t} au démarrage|{n} / {t} au démarrage", n = on, t = list.len())).size(22.0).strong());
                        ui.label(RichText::new(tr!("{s} en ce moment", s = human_bytes(running))).color(p.muted)).on_hover_text(tr!("Désactiver ne désinstalle rien"));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icons::button(ui, Icon::Refresh, 30.0, Look::tool(&p), tr!("Actualiser")).clicked() {
                            acts.push(Action::StartupRefresh);
                        }
                    });
                });
                ui.add_space(12.0);
                for (i, e) in list.iter().enumerate() {
                    let r_now = e.exe.as_ref().and_then(|x| ram.get(x)).copied();
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
                    let bg = if resp.hovered() { p.hover_bg } else { Color32::TRANSPARENT };
                    ui.painter().rect_filled(rect, chasse::cr(8.0), bg);
                    // interrupteur
                    let sw = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), vec2(36.0, 20.0));
                    let sr = ui.interact(sw, ui.id().with(("sw", i)), Sense::click());
                    ui.painter().rect_filled(sw, chasse::cr(10.0), if e.enabled { p.accent } else { p.soft });
                    let kx = if e.enabled { sw.right() - 10.0 } else { sw.left() + 10.0 };
                    ui.painter().circle_filled(pos2(kx, sw.center().y), 7.0, if e.enabled { p.on_accent } else { p.muted });
                    let locked = e.source.needs_admin() && !self.elevated;
                    let sr = sr.on_hover_text(if locked { tr!("Tous les utilisateurs : demande l’admin") } else if e.enabled { tr!("Désactiver au démarrage") } else { tr!("Activer au démarrage") });
                    if sr.clicked() && self.busy == 0 {
                        acts.push(Action::StartupToggle(i, !e.enabled));
                    }
                    let mut x = rect.left() + 58.0;
                    if let Some(exe) = e.exe.as_ref().filter(|_| e.existe) {
                        let key: Arc<str> = Arc::from(exe.as_str());
                        if let Some(tex) = self.icon(&key).and_then(|en| en.tex.clone()) {
                            ui.painter().image(tex.id(), Rect::from_center_size(pos2(x + 9.0, rect.center().y), vec2(18.0, 18.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        }
                    }
                    x += 28.0;
                    let maxw = rect.right() - 260.0 - x;
                    let top = Rect::from_min_max(pos2(x, rect.top() + 4.0), pos2(rect.right(), rect.center().y + 2.0));
                    let bot = Rect::from_min_max(pos2(x, rect.center().y), pos2(rect.right(), rect.bottom() - 4.0));
                    text_left(ui, top, x, &e.name, FontId::proportional(14.0), if e.enabled { p.text } else { p.muted }, maxw);
                    text_left(ui, bot, x, &format!("{} · {}", e.source.label(), e.command), FontId::proportional(11.5), p.muted, maxw);
                    match r_now {
                        Some((b, n)) => {
                            ui.painter().text(pos2(rect.right() - 120.0, rect.center().y), Align2::RIGHT_CENTER, human_bytes(b), FontId::proportional(14.0), p.live);
                            ui.painter().text(pos2(rect.right() - 16.0, rect.center().y), Align2::RIGHT_CENTER, tr!("en cours · {c}", c = n), FontId::proportional(11.5), p.muted);
                        }
                        None => {
                            ui.painter().text(pos2(rect.right() - 16.0, rect.center().y), Align2::RIGHT_CENTER, tr!("ne tourne pas"), FontId::proportional(11.5), p.muted);
                        }
                    }
                }
            });
        });
        self.actions.extend(acts);
    }
}

/// Nom d'une ligne du journal : le fichier est écrit en français, traduit à l'affichage.
pub(crate) fn journal_name(name: &str) -> String {
    match name.strip_suffix(" processus").and_then(|n| n.parse::<usize>().ok()) {
        Some(n) => tr!("{n} processus|{n} processus", n = n),
        None => tr!(name).to_string(),
    }
}

/// « :3000 » ou « 3000 » (que des chiffres) → port.
fn port_query(q: &str) -> Option<u16> {
    let t = q.trim();
    let d = t.strip_prefix(':')?;
    (!d.is_empty() && d.chars().all(|c| c.is_ascii_digit())).then(|| d.parse().ok()).flatten()
}



fn fmt_metric(m: crate::qol::Metric, v: f64) -> String {
    use crate::qol::Metric;
    match m {
        Metric::Cpu | Metric::Gpu => pct(v as f32),
        Metric::Mem => human_bytes(v as u64),
        Metric::Disk => human_rate(v),
    }
}

fn fmt_int(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(if socle::i18n::current() == "fr" { '\u{202F}' } else { ',' });
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::app::{App, Settings, View};
    use egui::{Event, Key, Modifiers, RawInput};

    fn press(ctx: &egui::Context, app: &mut App, key: Key, m: Modifiers) {
        let mut raw = RawInput::default();
        raw.events.push(Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: m });
        ctx.run_ui(raw, |ui| app.handle_keys(ui.ctx())).textures_delta.clear();
    }

    #[test]
    fn vues_ctrl_maj_lettre() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let cs = Modifiers { ctrl: true, shift: true, command: true, ..Default::default() };
        for (k, v) in [(Key::F, View::Hunter), (Key::G, View::Perf), (Key::D, View::Startup), (Key::P, View::Procs)] {
            press(&ctx, &mut app, k, cs);
            assert_eq!(app.s.view, v, "Ctrl+Maj+{k:?}");
        }
        assert!(!app.palette.is_open(), "Ctrl+Maj+P ne doit pas ouvrir la palette");
        // Ctrl+P seul : palette, pas de changement de vue
        app.s.view = View::Hunter;
        press(&ctx, &mut app, Key::P, Modifiers { ctrl: true, command: true, ..Default::default() });
        assert!(app.palette.is_open());
        assert_eq!(app.s.view, View::Hunter);
    }

    #[test]
    fn port_query() {
        assert_eq!(super::port_query(":3000"), Some(3000));
        assert_eq!(super::port_query(" :5173 "), Some(5173));
        assert_eq!(super::port_query("3000"), None);
        assert_eq!(super::port_query(":abc"), None);
        assert_eq!(super::port_query(":"), None);
    }

    /// AZERTY : la touche 4 envoie « ' » (Key::Quote) avec la touche physique Num4.
    #[test]
    fn ctrl_chiffre_azerty() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
        let mut raw = RawInput::default();
        raw.events.push(Event::Key { key: Key::Quote, physical_key: Some(Key::Num4), pressed: true, repeat: false, modifiers: ctrl });
        ctx.run_ui(raw, |ui| app.handle_keys(ui.ctx())).textures_delta.clear();
        assert_eq!(app.s.view, View::Startup);
        press(&ctx, &mut app, Key::Num2, ctrl);
        assert_eq!(app.s.view, View::Hunter);
    }
}

/// Raccourcis réglables (Ctrl+G, F5, Ctrl+T par défaut), avec ceux que l'utilisateur a changés.
pub fn raccourcis(s: &crate::app::Settings) -> Vec<socle::ui::raccourcis::Entree> {
    use socle::ui::raccourcis::{Entree, Raccourci};
    let mut v = vec![
        Entree::new("game", tr!("Mode avant de jouer"), Raccourci::lire("Ctrl+G")),
        Entree::new("sample", tr!("Mesurer maintenant"), Raccourci::lire("F5")),
        Entree::new("tree", tr!("Arbre / liste à plat"), Raccourci::lire("Ctrl+T")),
    ];
    for e in &mut v {
        if let Some(t) = s.raccourcis.get(&e.id) {
            e.raccourci = t.as_deref().and_then(Raccourci::lire);
        }
    }
    v
}

#[cfg(test)]
mod raccourcis_tests {
    #[test]
    fn raccourcis_relus() {
        let mut s = crate::app::Settings::default();
        assert_eq!(super::raccourcis(&s)[0].raccourci.map(|r| r.texte()).as_deref(), Some("Ctrl+G"));
        s.raccourcis.insert("tree".into(), Some("Ctrl+Maj+T".into()));
        s.raccourcis.insert("sample".into(), None);
        let v = super::raccourcis(&s);
        assert_eq!(v[2].raccourci.map(|r| r.texte()).as_deref(), Some("Ctrl+Maj+T"));
        assert_eq!(v[1].raccourci, None);
    }
}
