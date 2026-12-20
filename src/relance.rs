//! Relancer un serveur de dev coupé par Lookout : le journal garde sa ligne de commande et son
//! dossier. Ce qui ne peut pas revenir : les variables d'environnement du terminal d'origine, sa
//! sortie, et tout ce que le serveur avait en mémoire.
use crate::journal::Rec;
use crate::sampler::Proc;
use serde::{Deserialize, Serialize};
use socle::tr;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Relance {
    pub exe: String,
    pub cmd: String,
    pub dossier: String,
    #[serde(default)]
    pub ports: Vec<u16>,
}

/// Ce qu'il faut retenir d'un serveur **avant** de le couper. `None` si ce n'est pas un serveur de
/// dev, si son dossier est illisible, ou si sa commande contient un secret (jamais écrit dans le journal).
pub fn retenir(pid: u32, nom: &str, exe: Option<&str>, cmd: Option<&str>, ports: Vec<u16>) -> Option<Relance> {
    let (exe, cmd) = (exe?, cmd?);
    if ports.is_empty() || !crate::hunter::is_dev_tool(&nom.to_ascii_lowercase()) || crate::agent::contient_secret(cmd) {
        return None;
    }
    Some(Relance { exe: exe.into(), cmd: cmd.into(), dossier: crate::origine::dossier_travail(pid, Some(exe))?, ports })
}

/// Comme [`retenir`], pour la racine d'un arbre : les ports sont ceux de tout l'arbre.
pub fn retenir_arbre<'a>(racine: &Proc, arbre: impl Iterator<Item = &'a Proc>) -> Option<Relance> {
    let mut ports: Vec<u16> = arbre.flat_map(|p| p.ports.iter().filter(|x| x.tcp).map(|x| x.port)).collect();
    ports.sort_unstable();
    ports.dedup();
    retenir(racine.key.pid, &racine.name, racine.path.as_deref(), racine.cmd.as_deref(), ports)
}

/// Ligne de commande sans l'exe (guillemets et espaces d'origine gardés).
fn arguments(cmd: &str) -> &str {
    let c = cmd.trim_start();
    let exe = crate::hunter::split_args(c).first().map_or(0, |a| a.len());
    c[exe..].trim_start()
}

/// Relance dans une nouvelle fenêtre de terminal (`fenetre`), et attend `delai` pour voir s'il tient.
pub fn lancer(r: &Relance, fenetre: bool, delai: std::time::Duration) -> Result<std::process::Child, String> {
    use std::os::windows::process::CommandExt;
    if !std::path::Path::new(&r.dossier).is_dir() {
        return Err(tr!("dossier introuvable : {d}", d = r.dossier));
    }
    if !std::path::Path::new(&r.exe).is_file() {
        return Err(tr!("programme introuvable : {x}", x = r.exe));
    }
    // CREATE_NEW_CONSOLE, ou CREATE_NO_WINDOW pour les tests (règle n° 0)
    let options = if fenetre { 0x0000_0010 } else { 0x0800_0000 };
    let mut c = std::process::Command::new(&r.exe).raw_arg(arguments(&r.cmd)).current_dir(&r.dossier).creation_flags(options).spawn().map_err(|e| e.to_string())?;
    let t0 = std::time::Instant::now();
    while t0.elapsed() < delai {
        if let Ok(Some(s)) = c.try_wait() {
            return Err(tr!("il s’est arrêté aussitôt (code {c})", c = s.code().unwrap_or(-1)));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(c)
}

/// Serveurs coupés (7 jours) qu'on peut relancer, les plus récents d'abord : un par commande et
/// dossier, sans ceux déjà relancés ni ceux qui tournent de nouveau.
pub fn a_relancer(journal: &[Rec], maintenant: u64, tourne: impl Fn(&Relance) -> bool) -> Vec<(u64, String, Relance)> {
    let mut vus: Vec<&Relance> = Vec::new();
    let mut out = Vec::new();
    let mut recs: Vec<&Rec> = journal.iter().filter(|r| maintenant.saturating_sub(r.t) < 7 * 86_400).collect();
    recs.sort_by_key(|r| r.t);
    for r in recs.into_iter().rev() {
        let Some(l) = &r.relance else { continue };
        if vus.iter().any(|v| v.cmd == l.cmd && v.dossier == l.dossier) {
            continue;
        }
        vus.push(l);
        if r.what != "relancé" && !tourne(l) {
            out.push((r.t, r.name.clone(), l.clone()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn arguments_gardes_tels_quels() {
        assert_eq!(arguments(r#""C:\Program Files\nodejs\node.exe"  "a b.js" --x="1 2""#), r#""a b.js" --x="1 2""#);
        assert_eq!(arguments("node serveur.js"), "serveur.js");
        assert_eq!(arguments("node"), "");
    }

    #[test]
    fn liste_a_relancer() {
        let l = |d: &str| Relance { exe: "n".into(), cmd: "node s.js".into(), dossier: d.into(), ports: vec![3000] };
        let r = |t: u64, what: &str, x: Option<Relance>| Rec { t, what: what.into(), name: "node.exe".into(), bytes: 0, relance: x };
        let j = [r(100, "coupé", Some(l("a"))), r(200, "chassé", Some(l("b"))), r(250, "tué", None), r(300, "tué", Some(l("a"))), r(400, "relancé", Some(l("b"))), r(500, "tué", Some(l("c")))];
        let noms = |v: Vec<(u64, String, Relance)>| v.into_iter().map(|(t, _, r)| (t, r.dossier)).collect::<Vec<_>>();
        assert_eq!(noms(a_relancer(&j, 600, |_| false)), vec![(500, "c".into()), (300, "a".into())]);
        assert_eq!(noms(a_relancer(&j, 600, |r| r.dossier == "c")), vec![(300, "a".into())], "déjà reparti");
        assert!(a_relancer(&j, 600 + 8 * 86_400, |_| false).is_empty());
    }

    /// Aller-retour réel sur un node jetable : retenu, coupé, relancé sur le même port et dans le même dossier.
    #[test]
    fn couper_puis_relancer() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("lookout relance {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("mon serveur.js"), "require('http').createServer((q,r)=>r.end()).listen(48131,'127.0.0.1')").unwrap();
        let mut c = std::process::Command::new("node").arg("mon serveur.js").current_dir(&d).spawn().unwrap();
        let ecoute = |pid: u32| crate::sys::ports().get(&pid).is_some_and(|p| p.iter().any(|x| x.port == 48131));
        let attendre = |pid: u32| (0..300).any(|_| ecoute(pid) || { std::thread::sleep(Duration::from_millis(100)); false });
        assert!(attendre(c.id()));
        let exe = crate::sys::process_path(c.id());
        let cmd = crate::sys::process_cmdline(c.id());
        let r = retenir(c.id(), "node.exe", exe.as_deref(), cmd.as_deref(), vec![48131]).expect("serveur retenu");
        assert!(retenir(c.id(), "node.exe", exe.as_deref(), cmd.as_deref(), vec![]).is_none(), "pas un serveur");
        assert!(retenir(c.id(), "node.exe", exe.as_deref(), Some("node s.js --token abc"), vec![1]).is_none(), "jamais de secret dans le journal");
        c.kill().unwrap();
        let _ = c.wait();
        let mut n = lancer(&r, false, Duration::from_millis(300)).unwrap();
        assert!(attendre(n.id()));
        assert_eq!(crate::sys::process_cwd(n.id()).map(|x| x.trim_end_matches('\\').to_lowercase()), Some(d.to_string_lossy().to_lowercase()));
        // deuxième lancement : port déjà pris, l'échec est dit
        assert!(lancer(&r, false, Duration::from_secs(8)).is_err());
        n.kill().unwrap();
        let _ = n.wait();
        let _ = std::fs::remove_dir_all(&d);
        assert!(lancer(&r, false, Duration::ZERO).is_err(), "dossier disparu");
    }
}
