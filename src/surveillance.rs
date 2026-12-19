//! Vue « Surveillance » : alertes RAM / CPU, fuites mémoire et leurs réglages, plus la bande
//! d'alerte affichée au-dessus de toutes les vues. Aucune action n'est lancée toute seule :
//! chaque proposition est un bouton.
use crate::alertes::{self, Alerte, Metrique};
use crate::app::{Action, App, human_bytes, pct_int};
use crate::chasse::{cr, f};
use crate::fuites;
use egui::{Align, Color32, Frame, Layout, Margin, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use socle::icons::{self, Icon};
use socle::tr;

/// « 3,4 h » (« 3.4 h » en anglais), « 25 min » sous une heure.
pub fn duree(s: u64) -> String {
    if s < 3600 {
        return tr!("{n} min", n = (s / 60).max(1));
    }
    let h = format!("{:.1}", s as f64 / 3600.0);
    let h = if socle::i18n::current() == "fr" { h.replace('.', ",") } else { h };
    tr!("{n} h", n = h)
}

fn valeur_cause(m: Metrique, v: f64) -> String {
    match m {
        Metrique::Ram | Metrique::Vram => human_bytes(v as u64),
        Metrique::Cpu => pct_int(v as f32),
    }
}

/// Phrase d'une alerte : « RAM à 93 % depuis plus de 3 min ».
pub fn texte_alerte(a: &Alerte, minutes: u32) -> String {
    let base = match a.metrique {
        Metrique::Ram => tr!("RAM à {v} depuis plus de {d} min", v = pct_int(a.valeur), d = minutes),
        Metrique::Cpu => tr!("Processeur à {v} depuis plus de {d} min", v = pct_int(a.valeur), d = minutes),
        Metrique::Vram => tr!("Mémoire vidéo pleine : {s} débordent dans la RAM, les jeux peuvent saccader", s = human_bytes((a.valeur as f64 * (1u64 << 30) as f64) as u64)),
    };
    if a.differee { format!("{} · {}", tr!("Pendant le jeu"), base) } else { base }
}

/// Courbe pleine dans `r` : l'échelle part du minimum pour que la montée se voie.
fn courbe(ui: &Ui, r: Rect, pts: &[f32], couleur: Color32, fond: Color32) {
    ui.painter().rect_filled(r, cr(6.0), fond);
    if pts.len() < 2 {
        return;
    }
    let (lo, hi) = pts.iter().fold((f32::MAX, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
    let marge = (hi - lo).max(hi * 0.05).max(1.0);
    let r = r.shrink2(vec2(6.0, 6.0));
    let xy: Vec<egui::Pos2> = pts.iter().enumerate().map(|(i, v)| pos2(r.left() + r.width() * i as f32 / (pts.len() - 1) as f32, r.bottom() - r.height() * ((v - lo) / marge).clamp(0.0, 1.0))).collect();
    let mut mesh = egui::Mesh::default();
    let fc = couleur.gamma_multiply(0.18);
    for (i, p) in xy.iter().enumerate() {
        mesh.colored_vertex(*p, fc);
        mesh.colored_vertex(pos2(p.x, r.bottom()), fc);
        if i > 0 {
            let b = i as u32 * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
    ui.painter().add(Shape::line(xy, Stroke::new(1.6, couleur)));
}

impl App {
    /// Secondes depuis le lancement, décalées d'un jour : les séries de la démo remontent dans le passé.
    pub fn horloge(&self) -> u64 {
        86_400 + self.t0.elapsed().as_secs()
    }

    fn minutes_alerte(&self) -> u32 {
        self.s.alerte_min.clamp(1, 30)
    }

    /// Actions possibles pour une alerte, de la plus douce à la plus forte. Aucune pour un processus protégé.
    fn actions_alerte(&self, a: &Alerte) -> Vec<(String, Action)> {
        let mut v = Vec::new();
        let sures = self.safe_ghosts();
        if a.metrique == Metrique::Ram && !sures.is_empty() && a.chasseur >= 100 << 20 {
            v.push((tr!("Nettoyer le Chasseur ({s})", s = human_bytes(a.chasseur)), Action::Clean(sures.iter().map(|g| g.key).collect())));
        }
        if let Some((nom, dir)) = a.causes.iter().find_map(|c| c.projet.clone()) {
            v.push((tr!("Mettre le projet {x} en pause", x = nom), Action::SleepProject(dir)));
        }
        if let Some(c) = a.causes.iter().find(|c| c.fermable && !(a.metrique == Metrique::Vram && self.est_un_jeu(&c.cles))) {
            let nom = c.nom.clone();
            if c.fenetre {
                v.push((tr!("Fermer {x}", x = nom), Action::Close(c.cles.clone())));
            } else {
                v.push((tr!("Terminer {x}", x = nom), Action::Kill(c.cles.clone(), true)));
            }
        }
        v
    }

    /// Le jeu lui-même n'est jamais proposé à la fermeture quand la mémoire vidéo déborde.
    fn est_un_jeu(&self, cles: &[crate::sampler::Key]) -> bool {
        cles.iter().filter_map(|k| self.proc(*k)).any(|p| p.path.as_deref().is_some_and(crate::qol::is_game_path))
    }

    /// Bande d'alerte au-dessus du contenu (toutes les vues sauf Surveillance). Renvoie le haut du contenu.
    pub fn draw_bandeau(&mut self, ui: &mut Ui, m: Rect, haut: f32) -> f32 {
        let Some(a) = self.alertes.visibles.first().cloned() else { return haut };
        let p = self.pal;
        let r = Rect::from_min_max(pos2(m.left() + 24.0, haut + 8.0), pos2(m.right() - 24.0, haut + 8.0 + 40.0));
        ui.painter().rect_filled(r, cr(8.0), p.live_bg);
        ui.painter().rect_stroke(r, cr(8.0), Stroke::new(1.0, p.live.gamma_multiply(0.5)), egui::StrokeKind::Inside);
        let mut acts: Vec<Action> = Vec::new();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 4.0))).layout(Layout::right_to_left(Align::Center)));
        if icons::button(&mut child, Icon::Close, 24.0, icons::Look::tool(&p), tr!("Fermer")).clicked() {
            acts.push(Action::DismissAlert(0));
        }
        if child.add(egui::Button::new(RichText::new(tr!("Détails")).size(12.5))).clicked() {
            acts.push(Action::SetView(crate::app::View::Watch));
        }
        let cause = a.causes.iter().find(|c| !self.s.surv_ignore.iter().any(|i| i.eq_ignore_ascii_case(&c.nom))).cloned();
        if let Some(c) = &cause
            && child.add(egui::Button::new(RichText::new(tr!("Ignorer {x}", x = c.nom)).size(12.5))).clicked()
        {
            acts.push(Action::IgnoreApp(c.nom.clone()));
        }
        if let Some((l, act)) = self.actions_alerte(&a).into_iter().next()
            && child.add(egui::Button::new(RichText::new(l).size(12.5).strong())).clicked()
        {
            acts.push(act);
        }
        let gauche = Rect::from_min_max(r.min + vec2(12.0, 0.0), pos2(child.min_rect().left().max(r.left() + 200.0) - 8.0, r.max.y));
        let mut l = texte_alerte(&a, self.minutes_alerte());
        if let Some(c) = &cause {
            l = format!("{l} · {}", tr!("cause : {x} ({v})", x = c.nom, v = valeur_cause(a.metrique, c.valeur)));
        }
        let g = ui.painter().layout(l, f(13.0), p.text, gauche.width());
        let h = g.size().y;
        ui.painter().galley(pos2(gauche.left(), r.center().y - h / 2.0), g, p.text);
        self.actions.extend(acts);
        haut + 8.0 + 40.0
    }

    fn entete(ui: &mut Ui, p: &socle::theme::Palette, t: &str) {
        ui.add_space(14.0);
        ui.label(RichText::new(t.to_uppercase()).size(11.5).color(p.muted).strong());
        ui.add_space(4.0);
    }

    fn carte_alerte(&self, ui: &mut Ui, i: usize, a: &Alerte, acts: &mut Vec<Action>) {
        let p = self.pal;
        Frame::new().fill(p.live_bg).stroke(Stroke::new(1.0, p.live.gamma_multiply(0.5))).corner_radius(cr(10.0)).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(texte_alerte(a, self.minutes_alerte())).size(15.0).strong().color(p.live));
            for c in a.causes.iter().take(3) {
                let mut l = format!("{} · {}", c.nom, valeur_cause(a.metrique, c.valeur));
                if c.cles.len() > 1 {
                    l = format!("{l} · {}", tr!("{n} processus|{n} processus", n = c.cles.len()));
                }
                ui.label(RichText::new(l).size(13.0));
                if !c.fermable {
                    ui.label(RichText::new(tr!("{x} est protégé : aucune fermeture proposée.", x = c.nom)).size(11.5).color(p.muted));
                }
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for (l, act) in self.actions_alerte(a) {
                    if ui.add(egui::Button::new(RichText::new(l).size(12.5))).clicked() {
                        acts.push(act);
                    }
                }
                if let Some(c) = a.causes.first()
                    && ui.add(egui::Button::new(RichText::new(tr!("Ignorer {x}", x = c.nom)).size(12.5))).on_hover_text(tr!("Plus aucune alerte ni fuite pour cette appli (réglable plus bas)")).clicked()
                {
                    acts.push(Action::IgnoreApp(c.nom.clone()));
                }
                if ui.add(egui::Button::new(RichText::new(tr!("Fermer l’alerte")).size(12.5))).clicked() {
                    acts.push(Action::DismissAlert(i));
                }
            });
        });
        ui.add_space(8.0);
    }

    fn carte_fuite(&self, ui: &mut Ui, fa: &fuites::FuiteApp, acts: &mut Vec<Action>) {
        let p = self.pal;
        // processus encore vivants de cette appli : fenêtre ? protégé ?
        let vivants: Vec<&crate::sampler::Proc> = fa.cles.iter().filter_map(|k| self.proc(*k)).collect();
        let intouchables = self.snap.as_ref().map(|s| crate::qol::self_and_ancestors(s, self.self_pid)).unwrap_or_default();
        let protege = vivants.iter().any(|q| alertes::protege(q, &intouchables));
        let fenetre = vivants.iter().any(|q| q.window.is_some());
        Frame::new().fill(p.soft).corner_radius(cr(10.0)).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&*fa.name).size(15.0).strong());
                if fa.cles.len() > 1 {
                    ui.label(RichText::new(tr!("{n} processus|{n} processus", n = fa.cles.len())).size(12.0).color(p.muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(tr!("+{x} en {h}", x = human_bytes(fa.gain), h = duree(fa.duree_s))).size(15.0).strong().color(p.live));
                });
            });
            let rate = fa.mo_par_h();
            ui.label(RichText::new(tr!("environ {x} par heure · maintenant {s}", x = format!("{} {}", rate.round() as u64, if socle::i18n::current() == "fr" { "Mo" } else { "MB" }), s = human_bytes(fa.actuel))).size(12.0).color(p.muted));
            ui.add_space(4.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            courbe(ui, r, &fa.courbe, p.live, p.code);
            ui.add_space(6.0);
            if vivants.is_empty() {
                ui.label(RichText::new(tr!("Ce processus est terminé.")).size(12.0).color(p.muted));
            } else if protege {
                ui.label(RichText::new(tr!("{x} est protégé : aucune action proposée.", x = &*fa.name)).size(12.0).color(p.muted));
            } else {
                ui.horizontal_wrapped(|ui| {
                    let cles: Vec<crate::sampler::Key> = vivants.iter().map(|q| q.key).collect();
                    if fenetre {
                        if ui.add(egui::Button::new(RichText::new(tr!("Fermer {x}", x = &*fa.name)).size(12.5).strong())).on_hover_text(tr!("La fermer puis la relancer rend la mémoire")).clicked() {
                            acts.push(Action::Close(cles.clone()));
                        }
                    } else if ui.add(egui::Button::new(RichText::new(tr!("Terminer {x}", x = &*fa.name)).size(12.5).strong())).clicked() {
                        acts.push(Action::Kill(cles.clone(), true));
                    }
                    if ui.add(egui::Button::new(RichText::new(tr!("Mettre en veille")).size(12.5))).on_hover_text(tr!("Vide sa RAM sans la fermer : soulagement provisoire, la fuite continue")).clicked() {
                        acts.push(Action::Trim(cles));
                    }
                    if ui.add(egui::Button::new(RichText::new(tr!("Ignorer {x}", x = &*fa.name)).size(12.5))).clicked() {
                        acts.push(Action::IgnoreApp(fa.name.to_string()));
                    }
                });
            }
        });
        ui.add_space(8.0);
    }

    pub fn draw_watch(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let now = self.horloge();
        let apps = fuites::grouper(&self.suivi.fuites, &self.s.surv_ignore);
        let visibles = self.alertes.visibles.clone();
        let histo: Vec<Alerte> = self.alertes.histo.iter().skip(visibles.len()).take(5).cloned().collect();
        let mut acts = Vec::new();
        let mut sauver = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(24, 18)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr!("Surveillance")).size(22.0).strong());
                let suivi = if self.s.fuites_on {
                    tr!("{n} processus suivis depuis {d}|{n} processus suivis depuis {d}", n = self.suivi.suivis(), d = duree(self.suivi.observe_depuis(now)))
                } else {
                    tr!("Le suivi des fuites est désactivé.").to_string()
                };
                ui.label(RichText::new(suivi).color(p.muted));
                ui.label(RichText::new(tr!("Une fuite n’est signalée qu’après 2 h d’observation, et le suivi ne dure que tant que Lookout tourne.")).size(11.5).color(p.muted));

                Self::entete(ui, &p, tr!("Alertes"));
                if visibles.is_empty() {
                    ui.label(RichText::new(tr!("Aucune alerte en cours.")).color(p.add));
                }
                for (i, a) in visibles.iter().enumerate() {
                    self.carte_alerte(ui, i, a, &mut acts);
                }
                for a in &histo {
                    let ago = now.saturating_sub(a.t);
                    ui.label(RichText::new(format!("{} · {}", tr!("il y a {d}", d = duree(ago)), texte_alerte(a, self.minutes_alerte()))).size(12.0).color(p.muted));
                }

                Self::entete(ui, &p, tr!("Fuites mémoire"));
                if apps.is_empty() {
                    ui.label(RichText::new(tr!("Aucune fuite détectée.")).color(p.add));
                } else {
                    ui.label(RichText::new(tr!("{n} appli(s) dont la RAM monte sans arrêt|{n} appli(s) dont la RAM monte sans arrêt", n = apps.len())).color(p.live));
                    ui.add_space(6.0);
                }
                for fa in &apps {
                    self.carte_fuite(ui, fa, &mut acts);
                }

                Self::entete(ui, &p, tr!("Réglages"));
                ui.spacing_mut().slider_width = 200.0;
                if ui.checkbox(&mut self.s.fuites_on, tr!("Suivre les fuites mémoire")).changed() {
                    sauver = true;
                }
                for (m, label) in [(Metrique::Ram, tr!("Alerter quand la RAM dépasse")), (Metrique::Cpu, tr!("Alerter quand le processeur dépasse"))] {
                    let (val, defaut) = match m {
                        Metrique::Ram => (&mut self.s.alerte_ram, 90),
                        _ => (&mut self.s.alerte_cpu, 95),
                    };
                    ui.horizontal(|ui| {
                        let mut actif = *val > 0;
                        if ui.checkbox(&mut actif, label).changed() {
                            *val = if actif { defaut } else { 0 };
                            sauver = true;
                        }
                        ui.add_enabled_ui(actif, |ui| {
                            let r = ui.add(egui::Slider::new(val, 50..=99).suffix(if socle::i18n::current() == "fr" { " %" } else { "%" }));
                            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                                sauver = true;
                            }
                        });
                    });
                }
                if ui.checkbox(&mut self.s.alerte_vram, tr!("Alerter quand la mémoire vidéo déborde dans la RAM")).changed() {
                    sauver = true;
                }
                ui.horizontal(|ui| {
                    ui.label(tr!("pendant au moins"));
                    let r = ui.add(egui::Slider::new(&mut self.s.alerte_min, 1..=30).suffix(" min"));
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        sauver = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr!("ne pas ré-alerter avant"));
                    let r = ui.add(egui::Slider::new(&mut self.s.alerte_delai, 5..=240).suffix(" min"));
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        sauver = true;
                    }
                });
                ui.label(RichText::new(tr!("Pas d’alerte pendant un jeu ni une appli en plein écran : elle est montrée ensuite. Rien n’est jamais fermé tout seul.")).size(11.5).color(p.muted));
                if !self.s.surv_ignore.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(tr!("Applis ignorées")).size(12.0).color(p.muted));
                    ui.horizontal_wrapped(|ui| {
                        for n in self.s.surv_ignore.clone() {
                            if ui.button(format!("{n}  ×")).on_hover_text(tr!("Surveiller de nouveau")).clicked() {
                                acts.push(Action::UnignoreApp(n));
                            }
                        }
                    });
                }
                // coût mesuré du suivi (affiché discrètement)
                ui.add_space(12.0);
                ui.label(RichText::new(tr!("Coût du suivi : {c} ms toutes les 3 min", c = format!("{:.2}", self.suivi.cout_us as f32 / 1000.0))).size(11.0).color(p.muted));
            });
        });
        if sauver {
            self.s.save();
        }
        self.actions.extend(acts);
    }
}
