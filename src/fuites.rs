//! Fuites mémoire : un processus dont la RAM privée monte sans arrêt depuis des heures.
//!
//! Suivi léger : une mesure par processus toutes les 3 minutes (jamais à chaque image), seulement
//! pour ceux qui pèsent au moins 32 Mo, 200 mesures au plus par processus (10 h). Rien n'est écrit
//! sur le disque : le suivi ne dure que tant que Lookout tourne.
//!
//! Tendance robuste : la série est coupée en 6 tranches de même taille et on compare leurs
//! **médianes** (un pic isolé ne pèse rien). C'est une fuite seulement si
//! - la série couvre au moins 2 h ;
//! - les médianes montent à chaque tranche, sans aucune baisse notable (dents de scie : non) ;
//! - le gain atteint 200 Mo et 15 % du départ (petites dérives : non) ;
//! - ça monte encore à la fin (un cache qui se stabilise : non).
use crate::sampler::{Key, Proc};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// Secondes entre deux mesures d'un processus.
pub const PAS_S: u64 = 180;
/// Mesures gardées par processus (10 h).
pub const MAX_ECH: usize = 200;
/// Les processus plus légers ne sont pas suivis.
pub const MIN_MEM: u64 = 32 << 20;
/// Durée minimale observée avant de parler de fuite.
pub const DUREE_MIN_S: u64 = 2 * 3600;
const MIN_ECH: usize = 24;
/// Gain minimal (octets).
pub const GAIN_MIN: u64 = 200 << 20;
const TRANCHES: usize = 6;
const POINTS_COURBE: usize = 48;

/// Une série : (secondes, RAM privée en octets).
pub struct Serie {
    pub name: Arc<str>,
    pub ech: VecDeque<(u64, u64)>,
}

/// Fuite probable d'un processus.
#[derive(Clone, Debug)]
pub struct Fuite {
    pub key: Key,
    pub name: Arc<str>,
    /// octets gagnés entre le début et la fin de la série
    pub gain: u64,
    /// durée sur laquelle ce gain a été observé (s)
    pub duree_s: u64,
    pub actuel: u64,
    /// RAM au cours du temps, ~48 points (octets)
    pub courbe: Vec<f32>,
}

/// Une appli : toutes ses fuites (un navigateur a plusieurs processus).
#[derive(Clone, Debug)]
pub struct FuiteApp {
    pub name: Arc<str>,
    pub gain: u64,
    pub duree_s: u64,
    pub actuel: u64,
    pub courbe: Vec<f32>,
    pub cles: Vec<Key>,
}

impl FuiteApp {
    pub fn mo_par_h(&self) -> f64 {
        (self.gain as f64 / (1 << 20) as f64) / (self.duree_s.max(60) as f64 / 3600.0)
    }
}

fn mediane(v: &mut [u64]) -> u64 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// Tendance d'une série : `Some((gain, durée en s))` si c'est une fuite.
pub fn tendance(ech: &VecDeque<(u64, u64)>) -> Option<(u64, u64)> {
    let n = ech.len();
    if n < MIN_ECH || ech.back()?.0 - ech.front()?.0 < DUREE_MIN_S {
        return None;
    }
    let mut med = [0u64; TRANCHES];
    let mut tmil = [0u64; TRANCHES];
    for i in 0..TRANCHES {
        let (a, b) = (i * n / TRANCHES, (i + 1) * n / TRANCHES);
        let mut v: Vec<u64> = ech.range(a..b).map(|e| e.1).collect();
        med[i] = mediane(&mut v);
        tmil[i] = ech[(a + b) / 2].0;
    }
    let (mut hausses, mut baisses) = (0, 0);
    for w in med.windows(2) {
        if w[1] as f64 > w[0] as f64 * 1.005 {
            hausses += 1;
        } else if (w[1] as f64) < w[0] as f64 * 0.98 {
            baisses += 1;
        }
    }
    if baisses > 0 || hausses < TRANCHES - 2 {
        return None;
    }
    let (debut, fin) = (med[0], med[TRANCHES - 1]);
    if fin <= debut {
        return None;
    }
    let gain = fin - debut;
    if gain < GAIN_MIN || (fin as f64) < debut as f64 * 1.15 {
        return None;
    }
    // encore en hausse sur les deux dernières tranches (sinon : un cache qui s'est stabilisé)
    if ((fin - med[TRANCHES - 3]) as f64) < gain as f64 * 0.15 {
        return None;
    }
    Some((gain, (tmil[TRANCHES - 1] - tmil[0]).max(1)))
}

/// Série réduite à ~48 points (dernière valeur de chaque paquet).
fn courbe(ech: &VecDeque<(u64, u64)>) -> Vec<f32> {
    let n = ech.len();
    let pts = POINTS_COURBE.min(n);
    (0..pts).map(|i| ech[((i + 1) * n / pts).saturating_sub(1)].1 as f32).collect()
}

/// Regroupe les fuites par appli (nom d'exe), la plus grosse d'abord. `ignore` : noms d'exe
/// que l'utilisateur ne veut plus voir.
pub fn grouper(fuites: &[Fuite], ignore: &[String]) -> Vec<FuiteApp> {
    let mut apps: Vec<FuiteApp> = Vec::new();
    for f in fuites.iter().filter(|f| !ignore.iter().any(|i| i.eq_ignore_ascii_case(&f.name))) {
        match apps.iter_mut().find(|a| a.name.eq_ignore_ascii_case(&f.name)) {
            Some(a) => {
                a.gain += f.gain;
                a.actuel += f.actuel;
                a.cles.push(f.key);
                // la courbe affichée est celle du processus qui a le plus gagné
                if f.gain > a.gain - f.gain {
                    a.courbe = f.courbe.clone();
                }
                a.duree_s = a.duree_s.max(f.duree_s);
            }
            None => apps.push(FuiteApp { name: f.name.clone(), gain: f.gain, duree_s: f.duree_s, actuel: f.actuel, courbe: f.courbe.clone(), cles: vec![f.key] }),
        }
    }
    apps.sort_by_key(|a| std::cmp::Reverse(a.gain));
    apps
}

#[derive(Default)]
pub struct Suivi {
    series: HashMap<Key, Serie>,
    derniere: Option<u64>,
    debut: Option<u64>,
    /// fuites trouvées à la dernière mesure
    pub fuites: Vec<Fuite>,
    /// durée du dernier passage (µs), pour le coût affiché
    pub cout_us: u32,
}

impl Suivi {
    /// À appeler à chaque instantané : ne fait quelque chose que toutes les `PAS_S` secondes.
    pub fn observer(&mut self, now: u64, procs: &[Proc]) {
        if self.derniere.is_some_and(|d| now < d + PAS_S) {
            return;
        }
        let t0 = std::time::Instant::now();
        self.derniere = Some(now);
        self.debut.get_or_insert(now);
        let vivants: HashSet<Key> = procs.iter().map(|p| p.key).collect();
        self.series.retain(|k, _| vivants.contains(k));
        for p in procs {
            if p.mem < MIN_MEM && !self.series.contains_key(&p.key) {
                continue;
            }
            let s = self.series.entry(p.key).or_insert_with(|| Serie { name: p.name.clone(), ech: VecDeque::new() });
            if s.ech.len() >= MAX_ECH {
                s.ech.pop_front();
            }
            s.ech.push_back((now, p.mem));
        }
        self.fuites = self
            .series
            .iter()
            .filter_map(|(k, s)| {
                let (gain, duree_s) = tendance(&s.ech)?;
                Some(Fuite { key: *k, name: s.name.clone(), gain, duree_s, actuel: s.ech.back()?.1, courbe: courbe(&s.ech) })
            })
            .collect();
        self.cout_us = t0.elapsed().as_micros() as u32;
    }

    pub fn suivis(&self) -> usize {
        self.series.len()
    }

    /// Depuis combien de temps on observe (s).
    pub fn observe_depuis(&self, now: u64) -> u64 {
        self.debut.map_or(0, |d| now.saturating_sub(d))
    }

    /// Démo et tests : série fournie.
    pub fn injecter(&mut self, key: Key, name: &str, ech: Vec<(u64, u64)>) {
        self.derniere = ech.last().map(|e| e.0);
        self.series.insert(key, Serie { name: Arc::from(name), ech: ech.into() });
        self.recalculer();
    }

    /// Démo et tests : recalcule les fuites sans attendre le prochain pas.
    pub fn recalculer(&mut self) {
        self.fuites = self
            .series
            .iter()
            .filter_map(|(k, s)| {
                let (gain, duree_s) = tendance(&s.ech)?;
                Some(Fuite { key: *k, name: s.name.clone(), gain, duree_s, actuel: s.ech.back()?.1, courbe: courbe(&s.ech) })
            })
            .collect();
    }

    /// Un processus a-t-il une série ? (tests)
    #[cfg(test)]
    fn longueur(&self, k: Key) -> usize {
        self.series.get(&k).map_or(0, |s| s.ech.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MO: u64 = 1 << 20;

    /// 4 h de mesures, une toutes les 3 minutes, valeurs en Mo données par `f`.
    fn serie(n: usize, f: impl Fn(usize) -> u64) -> VecDeque<(u64, u64)> {
        (0..n).map(|i| (i as u64 * PAS_S, f(i) * MO)).collect()
    }

    /// bruit déterministe de ±`a` Mo
    fn bruit(i: usize, a: u64) -> u64 {
        ((i as u64 * 2654435761) >> 7) % (2 * a + 1)
    }

    #[test]
    fn fuite_reguliere() {
        let s = serie(80, |i| 500 + i as u64 * 5);
        let (gain, duree) = tendance(&s).expect("une hausse régulière de 400 Mo en 4 h est une fuite");
        assert!(gain > 300 * MO && gain < 420 * MO, "gain {}", gain / MO);
        assert!(duree > 3 * 3600 && duree < 4 * 3600, "durée {duree}");
    }

    #[test]
    fn fuite_avec_du_bruit() {
        let s = serie(80, |i| 500 + i as u64 * 5 + bruit(i, 15) - 15);
        assert!(tendance(&s).is_some(), "le bruit de ±15 Mo ne cache pas la fuite");
    }

    #[test]
    fn pic_isole_pas_une_fuite() {
        let s = serie(80, |i| if (40..43).contains(&i) { 2500 } else { 500 });
        assert!(tendance(&s).is_none(), "pic au milieu");
        let s = serie(80, |i| if i == 79 { 3000 } else { 500 });
        assert!(tendance(&s).is_none(), "pic sur la dernière mesure");
        let s = serie(80, |i| if i < 3 { 3000 } else { 500 });
        assert!(tendance(&s).is_none(), "pic au départ");
    }

    #[test]
    fn plateau_pas_une_fuite() {
        // un cache qui grandit puis se stabilise
        let s = serie(80, |i| 500 + (i.min(25) as u64) * 12);
        assert!(tendance(&s).is_none(), "cache stabilisé");
        // monte tout le long mais s'arrête pour les 2 dernières heures
        let s = serie(120, |i| 500 + (i.min(50) as u64) * 10);
        assert!(tendance(&s).is_none(), "plateau final");
    }

    #[test]
    fn dents_de_scie_pas_une_fuite() {
        let s = serie(80, |i| 500 + (i as u64 % 20) * 20);
        assert!(tendance(&s).is_none(), "dents de scie de 1 h");
        let s = serie(80, |i| 500 + (i as u64 % 7) * 40);
        assert!(tendance(&s).is_none(), "dents de scie rapides");
        // la mémoire est vidée de temps en temps (mise en veille) : pas de hausse continue
        let s = serie(80, |i| 500 + (i as u64 % 40) * 8);
        assert!(tendance(&s).is_none(), "hausse puis retour à zéro");
    }

    #[test]
    fn trop_court_ou_trop_petit() {
        assert!(tendance(&serie(30, |i| 500 + i as u64 * 20)).is_none(), "1 h 30 seulement");
        assert!(tendance(&serie(80, |i| 500 + i as u64 / 2)).is_none(), "+40 Mo en 4 h");
        assert!(tendance(&serie(80, |i| 8000 + i as u64 * 4)).is_none(), "+320 Mo sur 8 Go : moins de 15 %");
        assert!(tendance(&serie(80, |i| 2000 - i as u64 * 10)).is_none(), "décroissant");
        assert!(tendance(&VecDeque::new()).is_none());
    }

    fn proc(pid: u32, name: &str, mem_mo: u64) -> Proc {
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
            cpu: 0.0,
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

    #[test]
    fn echantillonnage_leger_et_borne() {
        let mut s = Suivi::default();
        let procs = vec![proc(10, "gros.exe", 500), proc(11, "petit.exe", 5)];
        // une mesure par seconde pendant 10 minutes : seulement 4 mesures prises
        for t in 0..600 {
            s.observer(t, &procs);
        }
        assert_eq!(s.longueur(procs[0].key), 4);
        assert_eq!(s.longueur(procs[1].key), 0, "sous 32 Mo : pas suivi");
        assert_eq!(s.suivis(), 1);
        // l'historique est borné
        for i in 0..400 {
            s.observer(1000 + i * PAS_S, &procs);
        }
        assert_eq!(s.longueur(procs[0].key), MAX_ECH);
        // un processus terminé disparaît
        s.observer(1_000_000, &[proc(12, "autre.exe", 100)]);
        assert_eq!(s.longueur(procs[0].key), 0);
        assert_eq!(s.suivis(), 1);
    }

    #[test]
    fn detection_de_bout_en_bout_et_regroupement() {
        let mut s = Suivi::default();
        // 4 h de mesures : deux processus « nav.exe » qui fuient, un « calme.exe » stable
        for i in 0..80u64 {
            let procs = vec![proc(1, "nav.exe", 500 + i * 5), proc(2, "nav.exe", 300 + i * 4), proc(3, "calme.exe", 800)];
            s.observer(i * PAS_S, &procs);
        }
        assert_eq!(s.fuites.len(), 2);
        let apps = grouper(&s.fuites, &[]);
        assert_eq!(apps.len(), 1, "regroupées par appli");
        assert_eq!(&*apps[0].name, "nav.exe");
        assert_eq!(apps[0].cles.len(), 2);
        assert!(apps[0].gain > 600 * MO);
        assert!(apps[0].courbe.len() <= POINTS_COURBE && apps[0].courbe.len() > 10);
        assert!(apps[0].mo_par_h() > 150.0);
        assert!(grouper(&s.fuites, &["NAV.exe".into()]).is_empty(), "appli ignorée");
    }

    /// Coût mesuré : 500 processus suivis, une mesure + l'analyse complète.
    #[test]
    fn cout_du_suivi() {
        let mut s = Suivi::default();
        let procs: Vec<Proc> = (0..500).map(|i| proc(100 + i, "x.exe", 100 + i as u64)).collect();
        for i in 0..200u64 {
            s.observer(i * PAS_S, &procs);
        }
        let t = std::time::Instant::now();
        for i in 200..220u64 {
            s.observer(i * PAS_S, &procs);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 20.0;
        eprintln!("suivi : 500 processus × 200 mesures, une prise + analyse = {ms:.2} ms (toutes les 3 min)");
        assert!(ms < 20.0, "{ms:.2} ms");
        // les appels entre deux prises ne coûtent presque rien
        let t = std::time::Instant::now();
        for _ in 0..1000 {
            s.observer(219 * PAS_S + 1, &procs);
        }
        let us = t.elapsed().as_secs_f64() * 1e6 / 1000.0;
        eprintln!("suivi : appel entre deux prises = {us:.3} µs");
        assert!(us < 5.0, "{us:.3} µs");
    }
}
