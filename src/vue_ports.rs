//! Vue « Ports » (Ctrl+6) : qui écoute, pour quel projet, avec quel outil, depuis quand ; les serveurs
//! coupés par Lookout, à relancer. Et « Pourquoi ça tourne ? » dans le volet de détails. L'origine
//! d'un processus est cherchée sur un fil à part, seulement quand une de ces vues en a besoin.
use crate::app::{Action, App};
use crate::chasse::cr;
use crate::hunter;
use crate::origine::{self, Origine, Source};
use crate::sampler::{Key, Proc};
use egui::{Align, Align2, Color32, FontId, Frame, Layout, Margin, Rect, RichText, Sense, Ui, pos2, vec2};
use socle::icons::{self, Icon, Look};
use socle::tr;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// Origines déjà calculées, par processus.
pub struct Origines {
    connues: HashMap<Key, Option<Arc<Origine>>>,
    demandees: HashSet<Key>,
    tx: Sender<(Key, Option<Origine>)>,
    rx: Receiver<(Key, Option<Origine>)>,
    /// processus du volet de détails dont l'origine a été demandée
    pub volet: Option<Key>,
    /// la vue Ports est affichée (ses origines ont été demandées à l'ouverture)
    pub ports_ouverts: bool,
}

impl Default for Origines {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Origines { connues: HashMap::new(), demandees: HashSet::new(), tx, rx, volet: None, ports_ouverts: false }
    }
}

impl Origines {
    pub fn lire(&self, k: Key) -> Option<Arc<Origine>> {
        self.connues.get(&k).cloned().flatten()
    }

    /// Calcule ces origines sur un fil ; `neuf` : même celles déjà connues (branche ou dossier changés).
    pub fn demander(&mut self, cles: impl Iterator<Item = Key>, neuf: bool, ctx: &egui::Context) {
        let cles: Vec<Key> = cles.filter(|k| (neuf || !self.connues.contains_key(k)) && self.demandees.insert(*k)).collect();
        if cles.is_empty() {
            return;
        }
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("origines".into())
            .spawn(move || {
                if crate::demo::enabled() {
                    for k in cles {
                        let _ = tx.send((k, crate::demo::origine(k)));
                    }
                } else {
                    let raws = crate::sys::query_processes(&mut Vec::new());
                    let services = crate::sys::services();
                    for k in cles {
                        let _ = tx.send((k, origine::calculer_dans(&raws, &services, k)));
                    }
                }
                ctx.request_repaint();
            })
            .ok();
    }

    pub fn recevoir(&mut self) {
        while let Ok((k, o)) = self.rx.try_recv() {
            self.demandees.remove(&k);
            self.connues.insert(k, o.map(Arc::new));
        }
    }

    pub fn oublier_morts(&mut self, vivant: impl Fn(&Key) -> bool) {
        self.connues.retain(|k, _| vivant(k));
    }
}

/// « Lancé depuis un terminal : WindowsTerminal.exe ».
fn phrase(o: &Origine) -> String {
    let x = o.source_nom.clone().unwrap_or_default();
    match o.source {
        Source::Service => tr!("Service Windows : {x}", x = x),
        Source::TachePlanifiee if x.is_empty() => tr!("Lancé par une tâche planifiée").into(),
        Source::TachePlanifiee => tr!("Lancé par la tâche planifiée {x}", x = x),
        Source::Demarrage => tr!("Lancé au démarrage de Windows : {x}", x = x),
        Source::Terminal => tr!("Lancé depuis un terminal : {x}", x = x),
        Source::Editeur => tr!("Lancé depuis un éditeur : {x}", x = x),
        Source::AgentIa => tr!("Lancé par un agent IA : {x}", x = x),
        Source::Docker => tr!("Lancé par Docker").into(),
        Source::Application => tr!("Lancé par {x}", x = x),
        Source::Bureau => tr!("Lancé à la main (bureau ou menu Démarrer)").into(),
        Source::ParentDisparu => tr!("Ce qui l’a lancé n’existe plus").into(),
        Source::Windows => tr!("Fait partie de Windows").into(),
    }
}

impl App {
    /// Demande les origines utiles à ce qui est affiché. Rien à faire la plupart du temps.
    pub fn suivre_origines(&mut self) {
        self.origines.recevoir();
        let ctx = self.ctx.clone();
        let ports = self.s.view == crate::app::View::Ports;
        if ports && let Some(snap) = self.snap.clone() {
            let neuf = !self.origines.ports_ouverts;
            self.origines.demander(snap.procs.iter().filter(|p| p.key.pid > 4 && p.ports.iter().any(|x| x.tcp)).map(|p| p.key), neuf, &ctx);
        }
        self.origines.ports_ouverts = ports && self.snap.is_some();
        let volet = self.cursor.filter(|k| self.s.view == crate::app::View::Procs && self.s.details && self.proc(*k).is_some());
        if volet != self.origines.volet {
            self.origines.volet = volet;
            self.origines.demander(volet.into_iter(), true, &ctx);
        }
    }

    /// « Pourquoi ça tourne ? » dans le volet de détails.
    pub fn draw_pourquoi(&self, ui: &mut Ui, pr: &Proc, acts: &mut Vec<Action>) {
        let p = self.pal;
        ui.add_space(6.0);
        ui.label(RichText::new(tr!("Pourquoi ça tourne ?").to_uppercase()).size(11.0).color(p.muted).strong());
        ui.add_space(2.0);
        let Some(o) = self.origines.lire(pr.key) else {
            ui.label(RichText::new(tr!("Recherche…")).size(12.0).color(p.muted));
            return;
        };
        let r = ui.label(RichText::new(phrase(&o)).size(13.0).color(if o.orphelin { p.live } else { p.text }));
        if o.source == Source::ParentDisparu {
            r.on_hover_text(tr!("Parent {p} disparu (orphelin)", p = pr.ppid));
        }
        if !o.ancetres.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                for a in o.ancetres.iter().rev() {
                    let k = Key { pid: a.pid, ctime: a.ctime };
                    let nom = a.nom.trim_end_matches(".exe");
                    if self.proc(k).is_some() {
                        if ui.link(RichText::new(nom).size(12.0)).on_hover_text(format!("{} · PID {}", a.nom, a.pid)).clicked() {
                            acts.push(Action::Select(k));
                        }
                    } else {
                        ui.label(RichText::new(nom).size(12.0).color(p.muted));
                    }
                    ui.label(RichText::new("›").size(12.0).color(p.muted));
                }
                ui.label(RichText::new(pr.name.trim_end_matches(".exe")).size(12.0));
            });
        }
        let mut lignes: Vec<(&str, String)> = Vec::new();
        if let Some(t) = &o.outil {
            lignes.push((tr!("Outil"), t.clone()));
        }
        if let Some(pj) = &o.projet {
            lignes.push((tr!("Projet"), pj.dossier.clone()));
            if let Some(b) = &pj.branche {
                lignes.push((tr!("Branche git"), b.clone()));
            }
        }
        if let Some(d) = o.dossier_travail.as_ref().filter(|d| o.projet.as_ref().is_none_or(|pj| !pj.dossier.eq_ignore_ascii_case(d))) {
            lignes.push((tr!("Dossier de travail"), d.clone()));
        }
        if !lignes.is_empty() {
            egui::Grid::new("pourquoi").num_columns(2).spacing(vec2(12.0, 5.0)).show(ui, |ui| {
                for (k, v) in lignes {
                    ui.label(RichText::new(k).color(p.muted).size(12.0));
                    ui.add(egui::Label::new(RichText::new(&v).size(12.0)).truncate()).on_hover_text(&v);
                    ui.end_row();
                }
            });
        }
        ui.add_space(6.0);
    }

    pub fn draw_ports(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let k = self.k();
        let Some(snap) = self.snap.clone() else { return };
        let intouchables = crate::qol::self_and_ancestors(&snap, self.self_pid);
        struct Ligne<'a> {
            pr: &'a Proc,
            o: Option<Arc<Origine>>,
            ports: Vec<&'a crate::sys::Port>,
        }
        let toutes: Vec<Ligne> = snap
            .procs
            .iter()
            .filter(|x| x.key.pid > 4)
            .filter_map(|pr| {
                let ports: Vec<_> = pr.ports.iter().filter(|x| x.tcp).collect();
                (!ports.is_empty()).then(|| Ligne { o: self.origines.lire(pr.key), pr, ports })
            })
            .collect();
        let dev = |l: &Ligne| hunter::is_dev_tool(&l.pr.name.to_ascii_lowercase()) || l.o.as_ref().is_some_and(|o| o.outil.is_some());
        let n_dev = toutes.iter().filter(|l| dev(l)).count();
        let n_tous = toutes.len();
        let mut lignes: Vec<Ligne> = toutes.into_iter().filter(|l| self.s.ports_tous || dev(l)).collect();
        // serveurs de dev d'abord, puis par port
        lignes.sort_by_key(|l| (!dev(l), l.ports[0].port));
        let coupes = crate::relance::a_relancer(&self.journal, crate::journal::now(), |r| snap.procs.iter().any(|x| x.cmd.as_deref() == Some(r.cmd.as_str()) && x.ports.iter().any(|y| r.ports.contains(&y.port))));
        let mut acts: Vec<Action> = Vec::new();
        egui::ScrollArea::vertical().id_salt("ports").auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(24, 18)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(tr!("{n} serveur de dev en écoute|{n} serveurs de dev en écoute", n = n_dev)).size(22.0).strong());
                        ui.label(RichText::new(tr!("{n} programme écoute sur un port TCP|{n} programmes écoutent sur un port TCP", n = n_tous)).color(p.muted));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.checkbox(&mut self.s.ports_tous, tr!("Montrer tous les programmes")).changed() {
                            self.s.save();
                        }
                    });
                });
                ui.add_space(12.0);
                if lignes.is_empty() {
                    ui.label(RichText::new(tr!("Aucun serveur de dev en cours.")).color(p.muted));
                }
                for l in &lignes {
                    let h = (50.0 * k).round();
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    if resp.hovered() || ui.rect_contains_pointer(rect) {
                        ui.painter().rect_filled(rect, cr(8.0), p.hover_bg);
                    }
                    let (y1, y2) = (rect.top() + 16.0 * k, rect.top() + 35.0 * k);
                    let xp = rect.left() + 10.0;
                    ui.painter().text(pos2(xp, y1), Align2::LEFT_CENTER, format!(":{}", l.ports[0].port), crate::chasse::fb(15.0), p.accent);
                    if l.ports.len() > 1 {
                        let autres = tr!("+{n} autre|+{n} autres", n = l.ports.len() - 1);
                        let r = ui.painter().text(pos2(xp, y2), Align2::LEFT_CENTER, autres, FontId::proportional(11.5), p.muted);
                        ui.interact(r, ui.id().with(("autres", l.pr.key)), Sense::hover()).on_hover_text(l.ports.iter().map(|x| format!(":{}", x.port)).collect::<Vec<_>>().join("  "));
                    }
                    // boutons : ouvrir, détails, terminer
                    let protege = crate::alertes::protege(l.pr, &intouchables);
                    let mut xb = rect.right() - 20.0;
                    let mut bouton = |ui: &mut Ui, icon: Icon, tip: &str| {
                        let r = Rect::from_center_size(pos2(xb, rect.center().y), vec2(28.0, 28.0));
                        xb -= 30.0;
                        let mut c = ui.new_child(egui::UiBuilder::new().id_salt(("bouton", l.pr.key, tip)).max_rect(r));
                        icons::button(&mut c, icon, 28.0, Look::tool(&p), tip).clicked()
                    };
                    if !protege && bouton(ui, Icon::Close, tr!("Terminer avec tous ses descendants")) {
                        acts.push(Action::Kill(vec![l.pr.key], true));
                    }
                    if bouton(ui, Icon::Info, tr!("Voir le processus")) {
                        acts.push(Action::Select(l.pr.key));
                    }
                    if dev(l) && bouton(ui, Icon::Link, tr!("Ouvrir http://localhost:port")) {
                        acts.push(Action::OuvrirPort(l.ports[0].port));
                    }
                    // âge et signaux
                    let xr = rect.right() - 108.0;
                    ui.painter().text(pos2(xr, y1), Align2::RIGHT_CENTER, tr!("depuis {d}", d = hunter::human_idle(l.pr.age_secs)), FontId::proportional(12.5), p.text);
                    let mut signaux: Vec<(&str, &str)> = Vec::new();
                    if l.ports.iter().any(|x| x.toutes) {
                        signaux.push((tr!("écoute sur 0.0.0.0"), tr!("Les autres appareils du réseau peuvent s’y connecter si le pare-feu le permet. Pour le garder sur ce PC, lance-le sur 127.0.0.1.")));
                    }
                    if l.o.as_ref().is_some_and(|o| o.orphelin) {
                        signaux.push((tr!("orphelin"), tr!("Ce qui l’a lancé n’existe plus : sans doute un terminal fermé.")));
                    }
                    let mut xs = xr;
                    for (i, (s, tip)) in signaux.iter().enumerate() {
                        if i > 0 {
                            let r = ui.painter().text(pos2(xs, y2), Align2::RIGHT_CENTER, " · ", FontId::proportional(11.5), p.muted);
                            xs = r.left();
                        }
                        let r = ui.painter().text(pos2(xs, y2), Align2::RIGHT_CENTER, s, FontId::proportional(11.5), if dev(l) { p.live } else { p.muted });
                        ui.interact(r, ui.id().with(("signal", i, l.pr.key)), Sense::hover()).on_hover_text(*tip);
                        xs = r.left();
                    }
                    // outil, projet, branche, dossier
                    let x = xp + 78.0 * k;
                    let max = xs.min(xr - 90.0) - 16.0 - x;
                    let (o, pj) = (l.o.as_deref(), l.o.as_ref().and_then(|o| o.projet.clone()));
                    let mut titre = o.and_then(|o| o.outil.clone()).unwrap_or_else(|| l.pr.name.to_string());
                    if let Some(pj) = &pj {
                        titre = format!("{titre} · {}", pj.nom);
                    }
                    let mut sous = vec![format!("{} ({})", l.pr.name, l.pr.key.pid)];
                    if let Some(pj) = &pj {
                        sous.extend(pj.branche.as_ref().map(|b| tr!("branche {b}", b = b)));
                        sous.push(pj.dossier.clone());
                    } else if let Some(d) = o.and_then(|o| o.dossier_travail.clone()) {
                        sous.push(d);
                    }
                    let ligne = |y: f32, t: &str, f: FontId, c: Color32| {
                        let g = socle::ui::trunc(ui, t, f, c, max);
                        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, c);
                    };
                    ligne(y1, &titre, FontId::proportional(14.0), p.text);
                    ligne(y2, &sous.join(" · "), FontId::proportional(11.5), p.muted);
                }
                if !coupes.is_empty() {
                    ui.add_space(16.0);
                    ui.label(RichText::new(tr!("Coupés par Lookout").to_uppercase()).size(11.5).color(p.muted).strong());
                    ui.add_space(4.0);
                    for (t, nom, r) in coupes.iter().take(8) {
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), (50.0 * k).round()), Sense::hover());
                        if ui.rect_contains_pointer(rect) {
                            ui.painter().rect_filled(rect, cr(8.0), p.hover_bg);
                        }
                        let (y1, y2) = (rect.top() + 16.0 * k, rect.top() + 35.0 * k);
                        ui.painter().text(pos2(rect.left() + 10.0, y1), Align2::LEFT_CENTER, r.ports.first().map(|x| format!(":{x}")).unwrap_or_default(), crate::chasse::fb(15.0), p.muted);
                        let mut c = ui.new_child(egui::UiBuilder::new().id_salt(("relance", *t, &r.cmd)).max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
                        let b = c.add_enabled(!self.elevated && self.busy == 0, egui::Button::new(RichText::new(tr!("Relancer")).size(12.5).strong()));
                        let b = if self.elevated { b.on_disabled_hover_text(tr!("Lookout tourne en administrateur : le serveur le serait aussi. Copie la commande, ou rouvre Lookout normalement.")) } else { b.on_hover_text(&r.cmd) };
                        if b.clicked() {
                            acts.push(Action::Relancer(nom.clone(), Box::new(r.clone())));
                        }
                        if icons::button(&mut c, Icon::Copy, 28.0, Look::tool(&p), tr!("Copier la commande")).clicked() {
                            acts.push(Action::Copy(format!("cd /d \"{}\" && {}", r.dossier, r.cmd)));
                        }
                        let x = rect.left() + 10.0 + 78.0 * k;
                        let max = c.min_rect().left() - 12.0 - x;
                        let projet = std::path::Path::new(&r.dossier).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        let titre = format!("{} · {}", origine::outil(nom, Some(&r.cmd), None).unwrap_or_else(|| nom.clone()), projet);
                        for (y, t, f, c) in [(y1, titre, FontId::proportional(14.0), p.text), (y2, format!("{} · {}", crate::journal::ago(*t), r.dossier), FontId::proportional(11.5), p.muted)] {
                            let g = socle::ui::trunc(ui, &t, f, c, max);
                            ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, c);
                        }
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new(tr!("Relancer rouvre la même commande dans le même dossier, dans un nouveau terminal. Pas restitués : les variables d’environnement de l’ancien terminal, son affichage, et ce que le serveur avait en mémoire.")).size(11.5).color(p.muted));
                }
            });
        });
        self.actions.extend(acts);
    }
}
