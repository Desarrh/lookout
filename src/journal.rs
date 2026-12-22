//! Journal des nettoyages : une ligne JSON par action dans %APPDATA%\Vigie\journal.jsonl.
use serde::{Deserialize, Serialize};
use std::io::Write;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Rec {
    /// secondes Unix
    pub t: u64,
    /// « tué », « chassé », « veille », « cache », « docker »
    pub what: String,
    pub name: String,
    pub bytes: u64,
    /// serveur de dev coupé : de quoi le relancer
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relance: Option<crate::relance::Relance>,
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn path() -> Option<std::path::PathBuf> {
    crate::app::Settings::dir().map(|d| d.join("journal.jsonl"))
}

pub fn append(recs: &[Rec]) {
    let Some(p) = path() else { return };
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        for r in recs {
            if let Ok(s) = serde_json::to_string(r) {
                let _ = writeln!(f, "{s}");
            }
        }
    }
}

/// Entrées des `days` derniers jours. Au-delà de 90 jours, le fichier est compacté.
pub fn load(days: u64) -> Vec<Rec> {
    let Some(p) = path() else { return Vec::new() };
    let Ok(s) = std::fs::read_to_string(&p) else { return Vec::new() };
    let mut all: Vec<Rec> = s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let n = now();
    // commandes gardées par une version qui reconnaissait moins de secrets : effacées du fichier
    let mut secrets = false;
    for r in &mut all {
        if r.relance.as_ref().is_some_and(|x| crate::agent::contient_secret(&x.cmd)) {
            r.relance = None;
            secrets = true;
        }
    }
    let keep: Vec<&Rec> = all.iter().filter(|r| n.saturating_sub(r.t) < 90 * 86_400).collect();
    if keep.len() < all.len() || secrets {
        let txt: String = keep.iter().filter_map(|r| serde_json::to_string(r).ok()).map(|l| l + "\n").collect();
        let _ = socle::paths::write_atomic(&p, txt.as_bytes());
    }
    all.into_iter().filter(|r| n.saturating_sub(r.t) < days * 86_400).collect()
}

/// Relevé d'inactivité : temps CPU et entrées-sorties de chaque processus au moment de l'enregistrement
/// (fermeture de Vigie, toutes les 5 min en cas de plantage, fin de `--avant-jeu`). Au lancement
/// suivant, un processus dont rien n'a bougé est inactif depuis au moins ce moment-là : c'est la
/// seule preuve d'inactivité d'avant l'ouverture. Rien ne tourne pendant que Vigie est fermée.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Releve {
    /// secondes Unix de l'enregistrement
    pub t: u64,
    /// (pid, date de création, temps CPU) : seul champ lu par les versions jusqu'à 0.10.0
    pub p: Vec<(u32, i64, i64)>,
    /// même ordre que `p` : (opérations d'entrée-sortie, calme prouvé depuis, en secondes Unix)
    pub c: Vec<(u64, u64)>,
}

/// Dernier état connu d'un processus, d'après le relevé.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vu {
    pub cpu: i64,
    /// (opérations d'entrée-sortie, calme depuis) ; absent des relevés d'avant 0.10.1
    pub calme: Option<(u64, u64)>,
}

impl Vu {
    /// Rien n'a bougé depuis le relevé : secondes de calme prouvées.
    pub fn calme_prouve(&self, cpu: i64, ops: u64, maintenant: u64) -> Option<u64> {
        self.calme.filter(|(o, _)| *o == ops && self.cpu == cpu).map(|(_, depuis)| maintenant.saturating_sub(depuis))
    }
}

impl Releve {
    fn path() -> Option<std::path::PathBuf> {
        crate::app::Settings::dir().map(|d| d.join("releve.json"))
    }
    pub fn save(procs: &[crate::sampler::Proc]) {
        let Some(p) = Self::path() else { return };
        let t = now();
        let mut r = Releve { t, ..Default::default() };
        for x in procs.iter().filter(|x| x.key.pid > 4) {
            r.p.push((x.key.pid, x.key.ctime, x.cpu_time));
            r.c.push((x.io_ops, t.saturating_sub(x.calme_secs as u64)));
        }
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec(&r) {
            let _ = socle::paths::write_atomic(&p, &b);
        }
    }
    /// (instant de l'enregistrement, (pid, ctime) → dernier état)
    pub fn load() -> Option<(u64, std::collections::HashMap<(u32, i64), Vu>)> {
        let r: Releve = serde_json::from_slice(&std::fs::read(Self::path()?).ok()?).ok()?;
        let calme = r.c.len() == r.p.len();
        Some((r.t, r.p.into_iter().enumerate().map(|(i, (pid, ct, cpu))| ((pid, ct), Vu { cpu, calme: calme.then(|| r.c[i]) })).collect()))
    }
}

pub fn ago(t: u64) -> String {
    let d = now().saturating_sub(t);
    if d < 60 {
        socle::tr!("à l’instant").into()
    } else if d < 3600 {
        socle::tr!("il y a {n} min", n = d / 60)
    } else if d < 86_400 {
        socle::tr!("il y a {n} h", n = d / 3600)
    } else {
        socle::tr!("il y a {n} j", n = d / 86_400)
    }
}
