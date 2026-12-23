//! Alertes RAM et CPU : quand la RAM totale ou le processeur reste au-dessus d'un seuil pendant un
//! temps réglable, Lookout dit qui en est la cause et propose une action. Jamais d'action
//! automatique : tout passe par un bouton.
//!
//! - anti-répétition : après une alerte, la même mesure ne ré-alerte qu'après un délai réglable ;
//!   une appli peut être ignorée pour toujours ;
//! - silence total pendant un jeu ou une appli en plein écran : l'alerte est mise de côté et
//!   montrée ensuite, marquée « pendant le jeu » ;
//! - jamais de proposition de fermeture pour un processus protégé, système ou ancêtre de Lookout.
use crate::app::vital;
use crate::hunter;
use crate::qol::Project;
use crate::sampler::{Key, Proc};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metrique {
    Ram,
    Cpu,
    /// mémoire vidéo pleine, qui déborde dans la RAM
    Vram,
}

impl Metrique {
    fn i(self) -> usize {
        self as usize
    }
}

/// Réglages (valeurs lues dans `Settings` à chaque mesure).
#[derive(Clone, Copy, Debug)]
pub struct Reglages {
    /// 0 = alerte désactivée
    pub ram_seuil: u32,
    pub cpu_seuil: u32,
    pub vram: bool,
    /// durée au-dessus du seuil avant d'alerter (s)
    pub duree_s: u64,
    /// délai avant de ré-alerter pour la même mesure (s)
    pub delai_s: u64,
}

impl Reglages {
    pub fn seuil(&self, m: Metrique) -> u32 {
        match m {
            Metrique::Ram => self.ram_seuil,
            Metrique::Cpu => self.cpu_seuil,
            // la mesure vaut 100 quand ça déborde, 0 sinon
            Metrique::Vram => self.vram as u32 * 50,
        }
    }
}

/// Une appli responsable (tous ses processus ensemble).
#[derive(Clone, Debug)]
pub struct Cause {
    pub nom: String,
    /// octets (RAM) ou % du processeur (CPU)
    pub valeur: f64,
    pub cles: Vec<Key>,
    /// aucune de ses processus n'est protégé : on peut proposer de la fermer
    pub fermable: bool,
    pub fenetre: bool,
    /// projet de dev (nom, dossier) auquel elle appartient et qui n'est pas déjà endormi
    pub projet: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Alerte {
    pub metrique: Metrique,
    pub valeur: f32,
    pub t: u64,
    pub causes: Vec<Cause>,
    /// RAM que le Chasseur peut récupérer sans risque (octets), pour une alerte RAM
    pub chasseur: u64,
    /// déclenchée pendant un jeu, montrée après
    pub differee: bool,
}

/// Secondes sous le seuil avant de retirer une alerte.
const RETOUR_AU_CALME: u64 = 10;

#[derive(Default)]
pub struct Alertes {
    depuis: [Option<u64>; 3],
    /// la mesure est redescendue depuis cet instant
    calme: [Option<u64>; 3],
    derniere: [Option<u64>; 3],
    pub visibles: Vec<Alerte>,
    differees: Vec<Alerte>,
    /// dernières alertes (mémoire seulement)
    pub histo: VecDeque<Alerte>,
    /// une alerte vient d'apparaître (la fenêtre peut clignoter dans la barre des tâches)
    pub nouvelle: bool,
}

impl Alertes {
    /// À appeler à chaque instantané. `construire` n'est appelée qu'au déclenchement ; elle
    /// renvoie `None` quand il ne reste aucune cause à montrer (tout est ignoré).
    pub fn evaluer(&mut self, now: u64, ram: f32, cpu: f32, vram_deborde: bool, silence: bool, r: &Reglages, mut construire: impl FnMut(Metrique) -> Option<Alerte>) {
        for (m, val) in [(Metrique::Ram, ram), (Metrique::Cpu, cpu), (Metrique::Vram, if vram_deborde { 100.0 } else { 0.0 })] {
            let i = m.i();
            let seuil = r.seuil(m) as f32;
            if r.seuil(m) == 0 {
                self.depuis[i] = None;
                continue;
            }
            if val >= seuil {
                self.calme[i] = None;
                let depuis = *self.depuis[i].get_or_insert(now);
                let calme = self.derniere[i].is_none_or(|d| now >= d + r.delai_s);
                let deja = self.visibles.iter().chain(&self.differees).any(|a| a.metrique == m);
                if now >= depuis + r.duree_s
                    && calme
                    && !deja
                    && let Some(mut a) = construire(m)
                {
                    self.derniere[i] = Some(now);
                    a.t = now;
                    // mémoire vidéo : `construire` a déjà mis les Go débordés
                    if m != Metrique::Vram {
                        a.valeur = val;
                    }
                    a.differee = silence;
                    if silence {
                        self.differees.push(a);
                    } else {
                        self.publier(a);
                    }
                }
            } else if val + 3.0 < seuil {
                // hystérésis : un creux de quelques points ne remet pas le compteur à zéro
                self.depuis[i] = None;
                // redescendue pour de bon : l'alerte n'a plus d'objet (celle d'un jeu reste 10 min, elle
                // raconte ce qui s'est passé)
                let calme = now.saturating_sub(*self.calme[i].get_or_insert(now));
                self.visibles.retain(|a| a.metrique != m || calme < if a.differee { 600 } else { RETOUR_AU_CALME });
            }
        }
        if !silence && !self.differees.is_empty() {
            for a in std::mem::take(&mut self.differees) {
                self.publier(a);
            }
        }
    }

    fn publier(&mut self, a: Alerte) {
        self.nouvelle = true;
        if self.histo.len() >= 20 {
            self.histo.pop_back();
        }
        self.histo.push_front(a.clone());
        self.visibles.push(a);
    }

    pub fn fermer(&mut self, i: usize) {
        if i < self.visibles.len() {
            self.visibles.remove(i);
        }
    }

    /// Retire les alertes dont la première cause vient d'être ignorée.
    pub fn oublier_appli(&mut self, nom: &str) {
        let hors = |a: &Alerte| a.causes.first().is_some_and(|c| c.nom.eq_ignore_ascii_case(nom));
        self.visibles.retain(|a| !hors(a));
        self.differees.retain(|a| !hors(a));
    }

    /// Démo et tests : alerte toute faite.
    pub fn injecter(&mut self, a: Alerte) {
        self.publier(a);
    }
}

/// Un processus qu'on ne propose jamais de fermer.
pub fn protege(p: &Proc, intouchables: &HashSet<Key>) -> bool {
    let n = p.name.to_ascii_lowercase();
    p.key.pid <= 4
        || p.session == 0
        || intouchables.contains(&p.key)
        || hunter::is_protected_name(&n)
        || vital(&n)
        || p.cmd.as_deref().is_some_and(hunter::is_ai_cmd)
}

/// Les applis les plus gourmandes pour `m`, regroupées par nom d'exe, sans celles qu'on ignore.
pub fn causes(procs: &[Proc], m: Metrique, ignore: &[String], intouchables: &HashSet<Key>, projets: &[Project], n: usize) -> Vec<Cause> {
    let mut par_nom: HashMap<String, Cause> = HashMap::new();
    for p in procs {
        if ignore.iter().any(|i| i.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        let v = match m {
            Metrique::Ram => p.mem as f64,
            Metrique::Cpu => p.cpu as f64,
            Metrique::Vram => (p.gpu_mem + p.gpu_part) as f64,
        };
        let c = par_nom.entry(p.name.to_ascii_lowercase()).or_insert_with(|| Cause { nom: p.name.to_string(), valeur: 0.0, cles: Vec::new(), fermable: true, fenetre: false, projet: None });
        c.valeur += v;
        c.cles.push(p.key);
        c.fenetre |= p.window.is_some();
        c.fermable &= !protege(p, intouchables);
    }
    let mut v: Vec<Cause> = par_nom.into_values().filter(|c| c.valeur > 0.0).collect();
    v.sort_by(|a, b| b.valeur.total_cmp(&a.valeur).then(a.nom.cmp(&b.nom)));
    v.truncate(n);
    for c in &mut v {
        c.projet = projets.iter().find(|pr| !pr.asleep() && c.cles.iter().any(|k| pr.keys.contains(k))).map(|pr| (pr.name.clone(), pr.dir.clone()));
        if !c.fermable {
            c.projet = None;
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const MO: u64 = 1 << 20;

    fn reg() -> Reglages {
        Reglages { ram_seuil: 90, cpu_seuil: 90, vram: true, duree_s: 120, delai_s: 1800 }
    }

    fn alerte(m: Metrique) -> Option<Alerte> {
        Some(Alerte { metrique: m, valeur: 0.0, t: 0, causes: Vec::new(), chasseur: 0, differee: false })
    }

    fn proc(pid: u32, name: &str, mem_mo: u64, cpu: f32) -> Proc {
        Proc {
            key: Key { pid, ctime: pid as i64 },
            ppid: 0,
            parent: None,
            name: Arc::from(name),
            path: None,
            cmd: None,
            session: 1,
            threads: 1,
            handles: 1,
            base_prio: 8,
            suspended: false,
            cpu,
            cpu_time: 0,
            mem: mem_mo * MO,
            commit: 0,
            peak_ws: 0,
            ws: 0,
            disk: 0.0,
            gpu: 0.0,
            gpu_mem: 0, gpu_part: 0,
            window: None,
            ports: Arc::from(Vec::new()),
            idle_secs: 0.0,
            age_secs: 0.0,
            idle_min: false,
            calme_secs: 0.0,
            io_ops: 0,
            clients: false,
            fige: false,
        }
    }

    /// Une mesure par seconde de `a` à `b`, valeur constante.
    fn serie(al: &mut Alertes, a: u64, b: u64, ram: f32, cpu: f32, silence: bool, r: &Reglages) {
        for t in a..b {
            al.evaluer(t, ram, cpu, false, silence, r, alerte);
        }
    }

    /// Débordement de la mémoire vidéo pendant un jeu : montré une fois le jeu fini, puis coupé par le réglage.
    #[test]
    fn memoire_video() {
        let mut al = Alertes::default();
        for t in 0..130 {
            al.evaluer(t, 10.0, 10.0, true, true, &reg(), |m| alerte(m).map(|a| Alerte { valeur: 1.4, ..a }));
        }
        assert!(al.visibles.is_empty());
        al.evaluer(130, 10.0, 10.0, false, false, &reg(), alerte);
        assert!(al.visibles.len() == 1 && al.visibles[0].metrique == Metrique::Vram && al.visibles[0].differee);
        assert_eq!(al.visibles[0].valeur, 1.4);
        let mut al = Alertes::default();
        for t in 0..400 {
            al.evaluer(t, 10.0, 10.0, true, false, &Reglages { vram: false, ..reg() }, alerte);
        }
        assert!(al.visibles.is_empty());
    }

    #[test]
    fn il_faut_durer() {
        let mut al = Alertes::default();
        serie(&mut al, 0, 119, 95.0, 10.0, false, &reg());
        assert!(al.visibles.is_empty(), "119 s au-dessus du seuil : pas encore");
        serie(&mut al, 119, 121, 95.0, 10.0, false, &reg());
        assert_eq!(al.visibles.len(), 1);
        assert_eq!(al.visibles[0].metrique, Metrique::Ram);
        assert!(al.nouvelle);
    }

    #[test]
    fn un_pic_court_ne_declenche_rien() {
        let mut al = Alertes::default();
        serie(&mut al, 0, 60, 95.0, 10.0, false, &reg());
        serie(&mut al, 60, 100, 50.0, 10.0, false, &reg()); // retombe nettement : compteur remis à zéro
        serie(&mut al, 100, 200, 95.0, 10.0, false, &reg());
        assert!(al.visibles.is_empty(), "deux pics de 60 s et 100 s ne font pas 120 s d'affilée");
    }

    #[test]
    fn un_creux_de_quelques_points_ne_remet_pas_a_zero() {
        let mut al = Alertes::default();
        serie(&mut al, 0, 60, 95.0, 0.0, false, &reg());
        serie(&mut al, 60, 70, 88.0, 0.0, false, &reg()); // 88 > 90 - 3 : hystérésis
        serie(&mut al, 70, 130, 95.0, 0.0, false, &reg());
        assert_eq!(al.visibles.len(), 1);
    }

    /// La mesure redescend : l'alerte s'en va, un simple creux ne suffit pas.
    #[test]
    fn retiree_quand_c_est_fini() {
        let mut al = Alertes::default();
        serie(&mut al, 0, 130, 95.0, 10.0, false, &reg());
        assert_eq!(al.visibles.len(), 1);
        serie(&mut al, 131, 136, 40.0, 10.0, false, &reg());
        serie(&mut al, 137, 140, 95.0, 10.0, false, &reg());
        assert_eq!(al.visibles.len(), 1, "un creux de 6 s ne compte pas");
        serie(&mut al, 141, 152, 40.0, 10.0, false, &reg());
        assert!(al.visibles.is_empty(), "40 % depuis 11 s");
        assert_eq!(al.histo.len(), 1, "elle reste dans l'historique");
    }

    #[test]
    fn anti_repetition() {
        let mut al = Alertes::default();
        let r = reg();
        serie(&mut al, 0, 200, 95.0, 0.0, false, &r);
        assert_eq!(al.visibles.len(), 1);
        al.fermer(0);
        // toujours trop haut : pas de nouvelle alerte avant le délai (30 min)
        serie(&mut al, 200, 1900, 95.0, 0.0, false, &r);
        assert!(al.visibles.is_empty(), "délai de 30 min pas écoulé");
        serie(&mut al, 1900, 2000, 95.0, 0.0, false, &r);
        assert_eq!(al.visibles.len(), 1, "délai écoulé : on ré-alerte");
        // tant qu'elle est affichée, pas de doublon
        serie(&mut al, 2000, 9000, 95.0, 0.0, false, &r);
        assert_eq!(al.visibles.len(), 1);
    }

    #[test]
    fn silence_en_jeu_puis_montree_apres() {
        let mut al = Alertes::default();
        let r = reg();
        serie(&mut al, 0, 300, 95.0, 95.0, true, &r);
        assert!(al.visibles.is_empty(), "rien ne s'affiche pendant le jeu");
        assert!(!al.nouvelle, "et rien ne clignote");
        assert!(al.histo.is_empty());
        serie(&mut al, 300, 301, 60.0, 10.0, false, &r);
        assert_eq!(al.visibles.len(), 2, "une alerte RAM et une CPU, regroupées à la sortie du jeu");
        assert!(al.visibles.iter().all(|a| a.differee));
        assert!(al.nouvelle);
    }

    #[test]
    fn mesure_desactivee_ou_sous_le_seuil() {
        let mut al = Alertes::default();
        let mut r = reg();
        r.ram_seuil = 0;
        serie(&mut al, 0, 500, 100.0, 50.0, false, &r);
        assert!(al.visibles.is_empty());
        r.cpu_seuil = 95;
        serie(&mut al, 500, 800, 100.0, 96.0, false, &r);
        assert_eq!(al.visibles.len(), 1);
        assert_eq!(al.visibles[0].metrique, Metrique::Cpu);
    }

    #[test]
    fn tout_ignore_pas_d_alerte() {
        let mut al = Alertes::default();
        serie(&mut al, 0, 300, 95.0, 0.0, false, &reg());
        al.fermer(0);
        let mut al = Alertes::default();
        for t in 0..300 {
            al.evaluer(t, 95.0, 0.0, false, false, &reg(), |_| None);
        }
        assert!(al.visibles.is_empty(), "aucune cause à montrer : silence");
        // et pas de délai consommé : dès qu'une cause existe, l'alerte part
        al.evaluer(301, 95.0, 0.0, false, false, &reg(), alerte);
        assert_eq!(al.visibles.len(), 1);
    }

    #[test]
    fn causes_regroupees_par_appli_et_protegees() {
        let procs = vec![
            proc(10, "nav.exe", 800, 1.0),
            proc(11, "nav.exe", 700, 1.0),
            proc(12, "node.exe", 900, 30.0),
            proc(13, "svchost.exe", 5000, 2.0),
            proc(14, "explorer.exe", 300, 0.0),
            proc(15, "lookout.exe", 200, 0.0),
            proc(16, "petit.exe", 1, 0.5),
        ];
        let intouchables: HashSet<Key> = [procs[5].key].into_iter().collect();
        let c = causes(&procs, Metrique::Ram, &[], &intouchables, &[], 4);
        assert_eq!(c[0].nom, "svchost.exe");
        assert!(!c[0].fermable, "svchost : jamais de fermeture");
        assert_eq!(c[1].nom, "nav.exe");
        assert_eq!(c[1].cles.len(), 2);
        assert!((c[1].valeur - 1500.0 * MO as f64).abs() < 1.0);
        assert!(c[1].fermable);
        assert_eq!(c[2].nom, "node.exe");
        let tous = causes(&procs, Metrique::Ram, &[], &intouchables, &[], 10);
        for nom in ["explorer.exe", "lookout.exe", "svchost.exe"] {
            assert!(!tous.iter().find(|c| c.nom == nom).unwrap().fermable, "{nom} protégé");
        }
        // le CPU : node en tête
        let c = causes(&procs, Metrique::Cpu, &[], &intouchables, &[], 2);
        assert_eq!(c[0].nom, "node.exe");
        // appli ignorée : elle disparaît des causes
        let c = causes(&procs, Metrique::Ram, &["SVCHOST.EXE".into()], &intouchables, &[], 2);
        assert_eq!(c[0].nom, "nav.exe");
    }

    #[test]
    fn un_agent_ia_n_est_jamais_fermable() {
        let mut p = proc(20, "node.exe", 500, 1.0);
        p.cmd = Some(Arc::from(r"node C:\x\node_modules\@anthropic-ai\claude-code\cli.js"));
        let c = causes(&[p], Metrique::Ram, &[], &HashSet::new(), &[], 1);
        assert!(!c[0].fermable);
    }

    #[test]
    fn projet_propose_seulement_s_il_est_eveille_et_fermable() {
        let procs = vec![proc(30, "node.exe", 900, 1.0), proc(31, "svchost.exe", 100, 1.0)];
        let pr = Project { name: "api".into(), dir: r"C:\Dev\api".into(), keys: vec![procs[0].key, procs[1].key], ram: 0, suspended: 0 };
        let c = causes(&procs, Metrique::Ram, &[], &HashSet::new(), &[pr.clone()], 2);
        assert_eq!(c[0].projet.as_ref().map(|p| p.0.as_str()), Some("api"));
        assert!(c[1].projet.is_none(), "processus protégé : aucun projet proposé");
    }

    #[test]
    fn ignorer_retire_les_alertes_visibles() {
        let mut al = Alertes::default();
        let mut a = alerte(Metrique::Ram).unwrap();
        a.causes.push(Cause { nom: "nav.exe".into(), valeur: 1.0, cles: vec![], fermable: true, fenetre: true, projet: None });
        al.injecter(a);
        al.oublier_appli("NAV.exe");
        assert!(al.visibles.is_empty());
    }

    /// Coût mesuré d'un passage de `evaluer` (appelé à chaque mesure) : négligeable.
    #[test]
    fn cout_de_l_evaluation() {
        let mut al = Alertes::default();
        let r = reg();
        let t = std::time::Instant::now();
        for i in 0..100_000u64 {
            al.evaluer(i, 40.0, 10.0, false, false, &r, alerte);
        }
        let ns = t.elapsed().as_secs_f64() * 1e9 / 100_000.0;
        eprintln!("alertes : evaluer = {ns:.0} ns par mesure");
        assert!(ns < 2000.0, "{ns:.0} ns");
    }
}
