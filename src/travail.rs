//! Actions longues exécutées hors du thread d'interface (`wsl --shutdown`, `docker stop`, kill
//! d'arbres, purge, plan d'alimentation) : l'interface prépare un **plan** à partir de la mesure,
//! un thread l'exécute, le résultat revient en toast. Plus aucun gel de l'interface.
//!
//! Aussi : l'état du mode jeu (plan d'alimentation à restaurer) dans son propre fichier
//! `%APPDATA%\Vigie\mode-jeu.json`, géré seulement par le mode jeu (plus dans les réglages).
use crate::app::{human_bytes, Settings};
use crate::journal::Rec;
use crate::sampler::Key;
use crate::sys;
use serde::{Deserialize, Serialize};
use socle::tr;

/// Un processus à terminer (enfants d'abord), avec ce qu'il faut pour l'afficher.
#[derive(Clone, Debug)]
pub struct Cible {
    pub key: Key,
    pub name: String,
    pub mem: u64,
}

/// Un fantôme à chasser.
#[derive(Clone, Debug)]
pub enum Remede {
    /// arbre de processus, enfants d'abord
    Tuer(Vec<Cible>),
    WslShutdown,
    DockerStop(String),
    /// processus Docker Desktop (enfants d'abord), puis `wsl --terminate docker-desktop`
    DockerQuit(Vec<Cible>),
}

#[derive(Clone, Debug)]
pub struct Chasse {
    /// serveur de dev : de quoi le relancer, noté dans le journal
    pub relance: Option<crate::relance::Relance>,
    pub name: String,
    pub ram: u64,
    pub remede: Remede,
}

#[derive(Clone, Debug, Default)]
pub struct PlanJeu {
    pub chasses: Vec<Chasse>,
    /// processus à mettre en veille (vider la RAM sans fermer)
    pub veille: Vec<Cible>,
    pub purge: bool,
    pub power: bool,
}

pub enum Travail {
    Nettoyer(Vec<Chasse>),
    Jeu(PlanJeu),
    /// fin du mode jeu : plan restauré, apps réveillées (préchargement)
    Finir,
    /// relancer un serveur de dev coupé par Lookout (nom, commande)
    Relancer(String, Box<crate::relance::Relance>),
    /// Ctrl+Maj+Échap ouvre Lookout, ou de nouveau le Gestionnaire de Windows (question admin)
    Gestionnaire(bool),
    /// activer ou non une entrée de démarrage (« tous les utilisateurs » : une question admin, pour elle seule)
    Demarrage(crate::startup::Entry, bool),
    /// lire la liste des applis au démarrage (un accès disque par ligne)
    ListeDemarrage,
    /// terminer des processus (enfants d'abord) ; `refus` : ceux qu'on n'a pas le droit de viser
    Terminer { cibles: Vec<Cible>, refus: Vec<String>, nom: String, serveurs: Vec<(String, crate::relance::Relance)> },
    /// suspendre ou reprendre
    Suspendre(Vec<Key>, bool),
    /// vider la mémoire sans fermer
    Veille(Vec<Cible>),
    /// endormir ou réveiller un projet (nom, processus)
    Sieste(String, Vec<Key>, bool),
    /// reprendre tout ce que Lookout a suspendu
    Reveiller(Vec<Key>),
    /// ouvrir un programme (« Exécuter… »)
    Executer(String),
    /// redémarrer l'Explorateur de Windows
    Explorateur,
}

/// Résultat renvoyé à l'interface.
#[derive(Default, Debug)]
pub struct Fini {
    pub message: String,
    pub erreur: bool,
    pub libere: u64,
    pub journal: Vec<Rec>,
    /// mode jeu : lancé (l'état est enregistré dans mode-jeu.json)
    pub jeu: bool,
    /// mode jeu : terminé
    pub fin: bool,
    /// l'état du remplacement du Gestionnaire est à relire
    pub gestionnaire: bool,
    /// liste des applis au démarrage, relue
    pub demarrage: Option<Vec<crate::startup::Entry>>,
}

pub fn tuer(cibles: &[Cible], errs: &mut Vec<String>) -> (usize, u64) {
    let (mut n, mut b) = (0, 0u64);
    // captures de la démo : aucun vrai processus, les lignes inventées disparaissent des mesures
    #[cfg(feature = "capture")]
    if crate::demo::enabled() {
        for c in cibles {
            crate::demo::retirer(c.key.pid);
            n += 1;
            b += c.mem;
        }
        return (n, b);
    }
    for c in cibles {
        match sys::kill(c.key.pid, c.key.ctime) {
            Ok(()) => {
                n += 1;
                b += c.mem;
            }
            Err(e) if !c.name.eq_ignore_ascii_case("conhost.exe") => errs.push(tr!("{a} : {b}", a = c.name, b = e)),
            Err(_) => {}
        }
    }
    (n, b)
}

/// Chasse une liste de fantômes. Renvoie (chassés, octets, erreurs, journal).
pub fn chasser(liste: &[Chasse]) -> (usize, u64, Vec<String>, Vec<Rec>) {
    let (mut n, mut freed, mut errs, mut recs) = (0, 0u64, Vec::new(), Vec::new());
    for c in liste {
        let res: Result<u64, String> = match &c.remede {
            // captures de la démo : ni WSL ni Docker réels
            #[cfg(feature = "capture")]
            r if crate::demo::enabled() && !matches!(r, Remede::Tuer(_)) => Err(String::new()),
            Remede::Tuer(cibles) => {
                let (k, b) = tuer(cibles, &mut errs);
                if k > 0 { Ok(b) } else { Err(String::new()) }
            }
            Remede::WslShutdown => sys::run_hidden("wsl.exe", &["--shutdown"]).map(|_| c.ram).map_err(|e| format!("wsl --shutdown : {e}")),
            Remede::DockerStop(id) => crate::docker::stop(id).map(|_| c.ram).map_err(|e| format!("docker stop : {e}")),
            Remede::DockerQuit(cibles) => {
                // proprement d'abord (Docker Desktop 4.37+), sinon on arrête ses processus
                let b = if sys::run_hidden("docker", &["desktop", "stop"]).is_ok() { c.ram } else { tuer(cibles, &mut errs).1 };
                let _ = sys::run_hidden("wsl.exe", &["--terminate", "docker-desktop"]);
                Ok(b.max(c.ram))
            }
        };
        match res {
            Ok(b) => {
                n += 1;
                freed += b;
                recs.push(Rec { t: crate::journal::now(), what: "chassé".into(), name: c.name.clone(), bytes: b, relance: c.relance.clone() });
            }
            Err(e) if !e.is_empty() => errs.push(e),
            Err(_) => {}
        }
    }
    (n, freed, errs, recs)
}

/// Vide la RAM de processus sans les fermer. Renvoie (processus, octets, journal par nom).
pub fn endormir(cibles: &[Cible]) -> (usize, u64, Vec<Rec>) {
    let (mut n, mut freed) = (0, 0u64);
    let mut by: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for c in cibles {
        if let Ok(b) = sys::trim(c.key.pid, c.key.ctime) {
            n += 1;
            freed += b;
            *by.entry(c.name.clone()).or_default() += b;
        }
    }
    let t = crate::journal::now();
    let recs = by.into_iter().filter(|(_, b)| *b > 1 << 20).map(|(name, bytes)| Rec { t, what: "veille".into(), name, bytes, relance: None }).collect();
    (n, freed, recs)
}

/// Suspend ou reprend ; ceux déjà dans l'état demandé sont sautés (les suspensions s'empileraient).
/// Renvoie ceux qui ont changé, et les erreurs.
pub fn suspendre(keys: &[Key], on: bool) -> (Vec<Key>, Vec<String>) {
    let now = sys::suspended_now();
    // au réveil, aussi ceux que Lookout vient de suspendre : PC chargé, Windows met un moment à les
    // figer, et un réveil qui ne les voit pas encore figés les laisserait suspendus. Reprendre un
    // processus qui tourne est sans effet.
    let connus = if on { Default::default() } else { figes() };
    let (mut faits, mut errs) = (Vec::new(), Vec::new());
    for k in keys.iter().filter(|k| if on { !now.contains(&(k.pid, k.ctime)) } else { now.contains(&(k.pid, k.ctime)) || connus.contains(k) }) {
        match sys::suspend(k.pid, k.ctime, on) {
            Ok(()) => faits.push(*k),
            Err(e) => errs.push(e),
        }
    }
    noter_figes(&now, &faits, on);
    // rendre la main une fois qu'ils sont vraiment figés : une deuxième demande ne s'empile pas
    if on && !faits.is_empty() {
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(2) {
            let la = sys::suspended_now();
            if faits.iter().all(|k| la.contains(&(k.pid, k.ctime))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    (faits, errs)
}

fn fichier_figes() -> Option<std::path::PathBuf> {
    Settings::dir().map(|d| d.join("suspendus.json"))
}

/// Processus que Lookout a suspendus, d'une session à l'autre (certains ont pu être repris ou fermés).
pub fn figes() -> std::collections::HashSet<Key> {
    let v: Vec<(u32, i64)> = fichier_figes().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v.into_iter().map(|(pid, ctime)| Key { pid, ctime }).collect()
}

/// Tient la liste à jour ; `avant` : ceux qui étaient suspendus juste avant l'action.
fn noter_figes(avant: &std::collections::HashSet<(u32, i64)>, faits: &[Key], on: bool) {
    static VERROU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _v = VERROU.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = fichier_figes() else { return };
    let mut l: Vec<(u32, i64)> = figes().into_iter().map(|k| (k.pid, k.ctime)).filter(|k| avant.contains(k)).collect();
    let faits = faits.iter().map(|k| (k.pid, k.ctime));
    if on { l.extend(faits) } else { l.retain(|k| !faits.clone().any(|f| f == *k)) }
    if l.is_empty() {
        let _ = std::fs::remove_file(p);
    } else {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = socle::paths::write_atomic(&p, &serde_json::to_vec(&l).unwrap_or_default());
    }
}

/// Endort un projet : processus suspendus, mémoire libérée. Renvoie (suspendus, octets, erreurs, journal).
pub fn sieste(nom: &str, keys: &[Key]) -> (usize, u64, Vec<String>, Vec<Rec>) {
    let (faits, errs) = suspendre(keys, true);
    let freed = faits.iter().map(|k| sys::trim(k.pid, k.ctime).unwrap_or(0)).sum();
    let journal = if faits.is_empty() { Vec::new() } else { vec![Rec { t: crate::journal::now(), what: "sieste".into(), name: nom.into(), bytes: freed, relance: None }] };
    (faits.len(), freed, errs, journal)
}

/// Réveille un projet : reprise, puis préchargement. Renvoie le nombre de processus repris.
pub fn reveil(keys: &[Key]) -> usize {
    let (faits, _) = suspendre(keys, false);
    for k in &faits {
        let _ = sys::prefetch(k.pid, k.ctime);
    }
    faits.len()
}

pub fn executer(t: Travail) -> Fini {
    match t {
        Travail::Terminer { cibles, refus, nom, serveurs } => {
            let mut errs = refus;
            let (n, libere) = tuer(&cibles, &mut errs);
            let mut journal = Vec::new();
            if n > 0 {
                let t = crate::journal::now();
                // une ligne pour l'action ; s'il y a plusieurs serveurs, une ligne de plus pour chacun des autres
                let mut serveurs = serveurs;
                let relance = serveurs.pop().map(|(_, x)| x);
                journal = serveurs.into_iter().map(|(n, x)| Rec { t, what: "tué".into(), name: n, bytes: 0, relance: Some(x) }).collect();
                journal.push(Rec { t, what: "tué".into(), name: nom, bytes: libere, relance });
            }
            let (message, erreur) = if errs.is_empty() {
                (tr!("{n} processus terminé(s) · {s} libérés|{n} processus terminé(s) · {s} libérés", n = n, s = human_bytes(libere)), false)
            } else {
                (tr!("{n} terminé(s), {f} échec(s) : {e}|{n} terminé(s), {f} échec(s) : {e}", n = n, f = errs.len(), e = errs[0]), true)
            };
            Fini { message, erreur, journal, ..Default::default() }
        }
        Travail::Suspendre(keys, on) => match suspendre(&keys, on).1.pop() {
            Some(e) => Fini { message: e, erreur: true, ..Default::default() },
            None => Fini { message: if on { tr!("Suspendu (Espace pour reprendre)") } else { tr!("Repris") }.into(), ..Default::default() },
        },
        Travail::Veille(cibles) => {
            let (n, freed, journal) = endormir(&cibles);
            let erreur = n == 0 && !cibles.is_empty();
            let message = if erreur { tr!("accès refusé (processus protégé ?)").into() } else { tr!("{n} processus en veille · {s} libérés|{n} processus en veille · {s} libérés", n = n, s = human_bytes(freed)) };
            Fini { message, erreur, journal, ..Default::default() }
        }
        Travail::Sieste(nom, keys, true) => {
            let (n, freed, mut errs, journal) = sieste(&nom, &keys);
            let message = if n > 0 {
                tr!("Projet « {x} » endormi : {n} processus suspendus, {s} libérés|Projet « {x} » endormi : {n} processus suspendus, {s} libérés", x = nom, n = n, s = human_bytes(freed))
            } else {
                errs.pop().unwrap_or_else(|| tr!("rien à endormir").into())
            };
            Fini { message, erreur: n == 0, journal, ..Default::default() }
        }
        Travail::Sieste(nom, keys, false) => {
            let n = reveil(&keys);
            Fini { message: tr!("Projet « {x} » réveillé : {n} processus|Projet « {x} » réveillé : {n} processus", x = nom, n = n), ..Default::default() }
        }
        Travail::Reveiller(keys) => {
            let n = reveil(&keys);
            Fini { message: tr!("{n} processus réveillé|{n} processus réveillés", n = n), ..Default::default() }
        }
        // réussi : la fenêtre ouverte le dit mieux qu'un message
        Travail::Executer(l) => match sys::executer(&l) {
            Ok(()) => Fini::default(),
            Err(e) => Fini { message: e, erreur: true, ..Default::default() },
        },
        Travail::Explorateur => match sys::relancer_explorateur() {
            Ok(()) => Fini { message: tr!("Explorateur redémarré").into(), ..Default::default() },
            Err(e) => Fini { message: tr!("Explorateur : {e}", e = e), erreur: true, ..Default::default() },
        },
        Travail::ListeDemarrage => Fini { demarrage: Some(crate::startup::list()), ..Default::default() },
        Travail::Nettoyer(liste) => {
            let (n, freed, errs, journal) = chasser(&liste);
            let (message, erreur) = if errs.is_empty() {
                (tr!("Nettoyage : {n} fantôme(s) chassé(s) · ~{s} libérés|Nettoyage : {n} fantôme(s) chassé(s) · ~{s} libérés", n = n, s = human_bytes(freed)), false)
            } else {
                (tr!("{n} chassé(s), {f} échec(s) : {e}|{n} chassé(s), {f} échec(s) : {e}", n = n, f = errs.len(), e = errs[0]), true)
            };
            Fini { message, erreur, libere: freed, journal, ..Default::default() }
        }
        Travail::Jeu(plan) => jouer(plan),
        Travail::Finir => {
            let (message, erreur, _) = finir();
            Fini { message, erreur, fin: true, ..Default::default() }
        }
        Travail::Demarrage(e, on) => {
            let r = if e.source.needs_admin() && !sys::is_elevated() {
                sys::run_elevated(&crate::startup::commande(&e, on), true);
                Ok(())
            } else {
                crate::startup::set_enabled(&e, on)
            };
            let liste = crate::startup::list();
            let fait = liste.iter().any(|x| x.source == e.source && x.name == e.name && x.enabled == on);
            let message = match (r, fait, on) {
                (Err(e), ..) => e,
                (_, true, true) => tr!("« {x} » activé au démarrage", x = e.name),
                (_, true, false) => tr!("« {x} » désactivé au démarrage", x = e.name),
                _ => tr!("la modification n’a pas été appliquée").into(),
            };
            Fini { message, erreur: !fait, demarrage: Some(liste), ..Default::default() }
        }
        Travail::Gestionnaire(on) => {
            let (message, erreur) = match sys::set_taskmgr(on) {
                Ok(()) => (if on { tr!("Ctrl+Maj+Échap ouvre maintenant Lookout") } else { tr!("Gestionnaire des tâches Windows rétabli") }.to_string(), false),
                Err(e) => (e, true),
            };
            Fini { message, erreur, gestionnaire: true, ..Default::default() }
        }
        Travail::Relancer(nom, r) => match crate::relance::lancer(&r, !socle::testmode::enabled(), std::time::Duration::from_secs(2)) {
            Ok(_) => Fini {
                message: tr!("« {x} » relancé, sans ses anciennes variables d’environnement", x = nom),
                journal: vec![Rec { t: crate::journal::now(), what: "relancé".into(), name: nom, bytes: 0, relance: Some(*r) }],
                ..Default::default()
            },
            Err(e) => Fini { message: tr!("« {x} » non relancé : {e}", x = nom, e = e), erreur: true, ..Default::default() },
        },
    }
}

fn jouer(plan: PlanJeu) -> Fini {
    let (mut parts, mut errs, mut journal, mut libere) = (Vec::new(), Vec::new(), Vec::new(), 0u64);
    if !plan.chasses.is_empty() {
        let (n, freed, e, r) = chasser(&plan.chasses);
        libere += freed;
        if n > 0 {
            parts.push(tr!("{n} fantôme(s), {s}|{n} fantôme(s), {s}", n = n, s = human_bytes(freed)));
        }
        errs.extend(e);
        journal.extend(r);
    }
    if !plan.veille.is_empty() {
        let (n, freed, r) = endormir(&plan.veille);
        // retenus pour le réveil de --apres-jeu / « Quitter le mode jeu »
        crate::cli::noter_veille(&plan.veille.iter().map(|c| c.key).collect::<Vec<_>>());
        libere += freed;
        journal.extend(r);
        if n > 0 && freed > 0 {
            parts.push(tr!("{n} app(s) en veille, {s}|{n} app(s) en veille, {s}", n = n, s = human_bytes(freed)));
        }
    }
    if plan.purge {
        let before = sys::standby_bytes().unwrap_or(0);
        match sys::purge_standby() {
            Ok(()) => {
                parts.push(tr!("cache vidé ({s})", s = human_bytes(before)));
                journal.push(Rec { t: crate::journal::now(), what: "cache".into(), name: "mémoire en veille".into(), bytes: before, relance: None });
            }
            Err(e) => errs.push(e),
        }
    }
    let mut etat = EtatJeu::load();
    etat.actif = true;
    if plan.power {
        match enter_power() {
            Ok(Some(prev)) => {
                if etat.prev_power.is_none() {
                    etat.prev_power = Some(prev);
                }
                etat.plan_pose = sys::active_power_scheme();
                parts.push(tr!("plan Performances élevées").into());
            }
            Ok(None) => {}
            Err(e) => errs.push(tr!("plan d’alimentation : {e}", e = e)),
        }
    }
    etat.save();
    let msg = if parts.is_empty() { tr!("Mode jeu actif — rien à nettoyer").to_string() } else { tr!("Mode jeu : {x}", x = parts.join(" · ")) };
    let (message, erreur) = if errs.is_empty() { (msg, false) } else { (format!("{msg} — {}", errs[0]), true) };
    Fini { message, erreur, libere, journal, jeu: true, ..Default::default() }
}

/// Passe en Performances élevées ; renvoie le plan précédent (à restaurer).
/// Ne rétrograde jamais un plan déjà au maximum (Ultimate et ses copies). Aucun powercfg sauf
/// pour recréer le plan s'il est masqué.
pub fn enter_power() -> Result<Option<String>, String> {
    let Some((prev, _, max)) = sys::active_power_info() else { return Err(tr!("plan actif illisible").into()) };
    if max {
        return Ok(None);
    }
    if sys::set_power_scheme(sys::HIGH_PERF).is_err() {
        // plan masqué sur certains PC : on le recrée depuis le modèle Windows
        let _ = sys::run_hidden("powercfg.exe", &["-duplicatescheme", sys::HIGH_PERF, sys::HIGH_PERF]);
        sys::set_power_scheme(sys::HIGH_PERF)?;
    }
    Ok(Some(prev))
}

/// Fin du mode jeu : restaure le plan d'alimentation et réveille les apps mises en veille.
/// Partagé par l'interface et `--apres-jeu`. Renvoie (message, erreur, apps réveillées).
pub fn finir() -> (String, bool, usize) {
    let mut parts = vec![tr!("Mode jeu terminé").to_string()];
    let mut err = false;
    let mut etat = EtatJeu::load();
    if let Some(prev) = etat.a_restaurer(sys::active_power_scheme()) {
        match sys::set_power_scheme(&prev) {
            Ok(()) => parts.push(tr!("plan « {x} » restauré", x = sys::power_scheme_name(&prev))),
            Err(e) => {
                parts.push(tr!("plan d’alimentation : {e}", e = e));
                err = true;
            }
        }
    }
    let (n, b) = crate::cli::reveiller();
    if n > 0 {
        parts.push(tr!("{n} app(s) réveillée(s) ({s} préchargés)|{n} app(s) réveillée(s) ({s} préchargés)", n = n, s = human_bytes(b)));
    }
    etat.actif = false;
    etat.save();
    (parts.join(" · "), err, n)
}

// ---------- état du mode jeu (fichier à part) ----------
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct EtatJeu {
    pub actif: bool,
    /// plan d'alimentation à restaurer en quittant le mode jeu
    pub prev_power: Option<String>,
    /// plan posé par le mode jeu (absent avant 0.10.1)
    pub plan_pose: Option<String>,
}

impl EtatJeu {
    /// Plan à remettre en quittant le mode jeu, une seule fois ; aucun si l'utilisateur a changé de plan
    /// entre-temps : le sien reste.
    fn a_restaurer(&mut self, actif: Option<String>) -> Option<String> {
        let pose = self.plan_pose.take();
        self.prev_power.take().filter(|_| pose.is_none() || pose == actif)
    }

    fn path() -> Option<std::path::PathBuf> {
        Settings::dir().map(|d| d.join("mode-jeu.json"))
    }
    pub fn load() -> EtatJeu {
        Self::path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Some(p) = Self::path() {
            let _ = socle::settings::save_to(&p, self);
        }
    }
    /// Reprend un `prev_power` resté dans l'ancien settings.json (versions précédentes).
    pub fn migrer(ancien: Option<String>) {
        if let Some(prev) = ancien {
            let mut e = Self::load();
            if e.prev_power.is_none() {
                e.prev_power = Some(prev);
                e.actif = true;
                e.save();
            }
        }
    }
}

#[cfg(test)]
mod reveil_rapide {
    use super::*;

    /// Réveillé sans attendre que Windows l'ait figé : il ne doit jamais rester suspendu.
    #[test]
    fn reveil_juste_apres_la_suspension() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("vigie-test-data");
        std::fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("VIGIE_DATA_DIR", &dir) };
        let mut child = crate::jetable("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let ctime = sys::query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == child.id()).unwrap().create_time;
        let k = Key { pid: child.id(), ctime };
        // noté par Lookout, mais pas encore vu figé
        noter_figes(&Default::default(), &[k], true);
        assert_eq!(suspendre(&[k], false).0, [k], "le réveil doit viser ce que Lookout a suspendu");
        assert!(!figes().contains(&k));
        for _ in 0..5 {
            assert_eq!(suspendre(&[k], true).0, [k]);
            assert!(sys::suspended_now().contains(&(k.pid, k.ctime)), "figé avant de rendre la main");
            assert!(suspendre(&[k], true).0.is_empty(), "une deuxième demande ne s'empile pas");
            assert_eq!(reveil(&[k]), 1);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!sys::suspended_now().contains(&(k.pid, k.ctime)));
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le plan choisi par l'utilisateur pendant le mode jeu n'est pas écrasé. Aucun plan réel touché.
    #[test]
    fn plan_change_en_cours_de_jeu() {
        let e = || EtatJeu { actif: true, prev_power: Some("avant".into()), plan_pose: Some("perf".into()) };
        assert_eq!(e().a_restaurer(Some("perf".into())).as_deref(), Some("avant"));
        assert_eq!(e().a_restaurer(Some("autre".into())), None);
        assert_eq!(EtatJeu { plan_pose: None, ..e() }.a_restaurer(Some("autre".into())).as_deref(), Some("avant"), "état écrit par une version précédente");
        let mut x = e();
        x.a_restaurer(None);
        assert!(x.prev_power.is_none() && x.plan_pose.is_none());
    }

    /// Mode jeu sur un processus jetable : mise en veille, veille.json fusionné (pas écrasé),
    /// état écrit dans mode-jeu.json. Ni purge ni plan d'alimentation (réglages de l'utilisateur).
    #[test]
    fn jeu_sur_faux_processus_et_fusion_veille() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("test-data-jeu");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("VIGIE_DATA_DIR", &dir) };
        let mut kids: Vec<std::process::Child> = (0..2)
            .map(|_| crate::jetable("powershell").args(["-NoProfile", "-Command", "$b = New-Object byte[] 30000000; for($i=0;$i -lt $b.Length;$i+=4096){$b[$i]=1}; Start-Sleep 20"]).spawn().unwrap())
            .collect();
        std::thread::sleep(std::time::Duration::from_secs(3));
        let raws = sys::query_processes(&mut Vec::new());
        let cible = |c: &std::process::Child| {
            let r = raws.iter().find(|r| r.pid == c.id()).unwrap();
            Cible { key: Key { pid: r.pid, ctime: r.create_time }, name: r.name.clone(), mem: r.private_ws }
        };
        // deux modes jeu de suite, une app chacun : les deux doivent rester dans veille.json
        for k in &kids {
            let f = executer(Travail::Jeu(PlanJeu { veille: vec![cible(k)], ..Default::default() }));
            assert!(f.jeu && !f.erreur, "{}", f.message);
        }
        let v: Vec<crate::cli::Endormi> = serde_json::from_slice(&std::fs::read(dir.join("veille.json")).unwrap()).unwrap();
        assert_eq!(v.len(), 2, "veille.json doit fusionner, pas écraser");
        assert!(EtatJeu::load().actif);
        let f = executer(Travail::Finir);
        assert!(f.message.contains("2 app(s) réveillée(s)"), "{}", f.message);
        assert!(!EtatJeu::load().actif);
        for k in &mut kids {
            let _ = k.kill();
            let _ = k.wait();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
