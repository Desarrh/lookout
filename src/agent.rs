//! Sortie JSON pour assistants IA et scripts, sans fenêtre et en **lecture seule** :
//! `--port <n>`, `--pourquoi <pid>`, `--qui-utilise <chemin>`. Mode d'emploi : `docs/agents.md`.
//! Une ligne JSON sur la sortie standard. Codes de sortie : 0 trouvé, 1 rien, 2 demande invalide,
//! 3 rien trouvé mais recherche incomplète.
use crate::hunter;
use crate::origine;
use crate::sampler::Key;
use crate::sys::{self, Raw};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Bornes de `--qui-utilise` sur un dossier.
const MAX_FICHIERS: usize = 5000;
const MAX_TEMPS: Duration = Duration::from_secs(5);
/// Une question à Restart Manager coûte de 0,05 à 2 s quel que soit le nombre de fichiers : gros lots, en parallèle.
const LOT: usize = 500;
const FILS: usize = 4;

/// Exécute la commande si c'en est une de ce module ; renvoie le code de sortie.
pub fn commande(args: &[String]) -> Option<i32> {
    let (i, cmd) = args.iter().enumerate().find(|(_, a)| ["--port", "--pourquoi", "--qui-utilise"].contains(&a.as_str()))?;
    let arg = args.get(i + 1).map(|a| a.trim()).filter(|a| !a.is_empty() && !a.starts_with("--"));
    let (v, code) = match (cmd.as_str(), arg) {
        (_, None) => erreur("argument manquant"),
        ("--port", Some(a)) => match a.trim_start_matches(':').parse::<u16>() {
            Ok(p) if p > 0 => port(p),
            _ => erreur("port invalide (1 à 65535)"),
        },
        ("--pourquoi", Some(a)) => match a.parse::<u32>() {
            Ok(p) => pourquoi(p),
            _ => erreur("PID invalide"),
        },
        (_, Some(a)) => qui_utilise(a),
    };
    println!("{v}");
    Some(code)
}

fn erreur(m: &str) -> (Value, i32) {
    (json!({"v": 1, "erreur": m}), 2)
}

/// Tout ce qui est commun à plusieurs fiches, lu une fois.
struct Vue {
    raws: Vec<Raw>,
    services: HashMap<u32, Vec<String>>,
    ports: HashMap<u32, Vec<sys::Port>>,
    intouchables: HashSet<u32>,
}

impl Vue {
    fn lire() -> Vue {
        let raws = sys::query_processes(&mut Vec::new());
        let moi = raws.iter().find(|r| r.pid == std::process::id()).map(|r| Key { pid: r.pid, ctime: r.create_time });
        let intouchables = moi.map(|k| origine::ancetres(&raws, k)).unwrap_or_default().iter().map(|m| m.pid).collect();
        Vue { services: sys::services(), ports: sys::ports(), intouchables, raws }
    }

    fn fiche(&self, r: &Raw) -> Value {
        let k = Key { pid: r.pid, ctime: r.create_time };
        let cmd = sys::process_cmdline(r.pid);
        let o = origine::calculer_dans(&self.raws, &self.services, k);
        let n = r.name.to_ascii_lowercase();
        // pourquoi un assistant ne doit pas l'arrêter sans demander
        let prudence = if r.pid <= 4 || crate::app::CRITICAL.contains(&n.as_str()) {
            Some("vital pour Windows")
        } else if self.intouchables.contains(&r.pid) {
            Some("a lancé cette commande")
        } else if cmd.as_deref().is_some_and(hunter::is_ai_cmd) {
            Some("agent IA")
        } else if self.services.contains_key(&r.pid) {
            Some("service Windows")
        } else if hunter::is_protected_name(&n) {
            Some("protégé par Lookout")
        } else {
            None
        };
        let ports: Vec<Value> = self.ports.get(&r.pid).into_iter().flatten().filter(|p| p.tcp).map(|p| json!({"port": p.port, "toutes_interfaces": p.toutes, "local": p.local_only})).collect();
        json!({
            "pid": r.pid, "nom": r.name, "exe": sys::process_path(r.pid), "commande": cmd.as_deref().map(masquer),
            "ram_mo": r.private_ws >> 20, "age_s": sys::age_secs(r.create_time), "suspendu": r.suspended,
            "ports_tcp": ports, "origine": o, "prudence": prudence,
        })
    }
}

fn port(n: u16) -> (Value, i32) {
    let v = Vue::lire();
    let qui = |tcp: bool| -> Vec<Value> { v.raws.iter().filter(|r| v.ports.get(&r.pid).is_some_and(|ps| ps.iter().any(|p| p.tcp == tcp && p.port == n))).map(|r| v.fiche(r)).collect() };
    let (tcp, udp) = (qui(true), qui(false));
    let code = i32::from(tcp.is_empty() && udp.is_empty());
    (json!({"v": 1, "port": n, "libre": code == 1, "tcp": tcp, "udp": udp}), code)
}

fn pourquoi(pid: u32) -> (Value, i32) {
    let v = Vue::lire();
    match v.raws.iter().find(|r| r.pid == pid) {
        Some(r) => (json!({"v": 1, "existe": true, "processus": v.fiche(r)}), 0),
        None => (json!({"v": 1, "existe": false, "pid": pid}), 1),
    }
}

/// Fichiers d'un dossier, sans suivre les liens, borné en nombre et en temps. Faux = incomplet.
fn fichiers(dossier: &Path, fin: Instant) -> (Vec<PathBuf>, bool) {
    let (mut pile, mut out, mut complet) = (vec![dossier.to_path_buf()], Vec::new(), true);
    while let Some(d) = pile.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            complet = false;
            continue;
        };
        for e in rd.flatten() {
            if out.len() >= MAX_FICHIERS || Instant::now() > fin {
                return (out, false);
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => pile.push(e.path()),
                Ok(t) if t.is_file() => out.push(e.path()),
                _ => {}
            }
        }
    }
    (out, complet)
}

fn qui_utilise(arg: &str) -> (Value, i32) {
    let t0 = Instant::now();
    let Ok(chemin) = std::path::absolute(arg.trim_matches('"')) else { return erreur("chemin invalide") };
    let Ok(meta) = std::fs::metadata(&chemin) else { return erreur("chemin introuvable") };
    let fin = t0 + MAX_TEMPS;
    let (liste, mut complet) = if meta.is_dir() { fichiers(&chemin, t0 + MAX_TEMPS / 2) } else { (vec![chemin.clone()], true) };
    // (pid, date de création) → raisons
    let mut qui: BTreeMap<(u32, i64), HashSet<&'static str>> = BTreeMap::new();
    // Restart Manager ne rend pas la main pendant une question : sur des fils à part, pour tenir la borne de temps
    let (tx, rx) = std::sync::mpsc::channel();
    let lots: Vec<Vec<PathBuf>> = liste.chunks(LOT).map(<[_]>::to_vec).collect();
    let attendus = lots.len();
    let file = std::sync::Arc::new(std::sync::Mutex::new(lots));
    for _ in 0..FILS.min(attendus) {
        let (tx, file) = (tx.clone(), file.clone());
        std::thread::spawn(move || {
            loop {
                let Some(l) = file.lock().ok().and_then(|mut f| f.pop()) else { return };
                if tx.send((l.len(), sys::utilisateurs_de(&l))).is_err() {
                    return;
                }
            }
        });
    }
    drop(tx);
    let (mut recus, mut examines) = (0, 0);
    while recus < attendus {
        match rx.recv_timeout(fin.saturating_duration_since(Instant::now())) {
            Ok((n, Ok(ps))) => {
                examines += n;
                recus += 1;
                for p in ps {
                    qui.entry(p).or_default().insert("fichier ouvert");
                }
            }
            Ok((_, Err(_))) => {
                recus += 1;
                complet = false;
            }
            Err(_) => {
                complet = false;
                break;
            }
        }
    }
    let v = Vue::lire();
    if meta.is_dir() {
        // un terminal resté dans le dossier le bloque aussi, sans y avoir de fichier ouvert
        let session = sys::current_session();
        for r in v.raws.iter().filter(|r| r.session == session && r.pid > 4) {
            if origine::dossier_travail(r.pid, sys::process_path(r.pid).as_deref()).is_some_and(|d| sous(&d, &chemin)) {
                qui.entry((r.pid, r.create_time)).or_default().insert("dossier de travail");
            }
        }
    }
    qui.retain(|(pid, _), _| *pid != std::process::id());
    let ps: Vec<Value> = qui
        .iter()
        .filter_map(|((pid, ct), raisons)| {
            let r = v.raws.iter().find(|r| r.pid == *pid && r.create_time == *ct)?;
            let mut f = v.fiche(r);
            let mut l: Vec<&str> = raisons.iter().copied().collect();
            l.sort();
            f["raisons"] = json!(l);
            Some(f)
        })
        .collect();
    let code = if !ps.is_empty() {
        0
    } else if complet {
        1
    } else {
        3
    };
    (json!({"v": 1, "chemin": chemin.to_string_lossy(), "dossier": meta.is_dir(), "fichiers_examines": examines, "complet": complet, "processus": ps, "ms": t0.elapsed().as_millis() as u64}), code)
}

/// `d` est-il `racine` ou dans `racine` ?
fn sous(d: &str, racine: &Path) -> bool {
    let n = |s: &str| s.trim_end_matches('\\').to_lowercase() + "\\";
    n(d).starts_with(&n(&racine.to_string_lossy()))
}

/// Nom d'option ou de variable qui annonce un secret : `--token`, `--auth`, `Pwd`, `MY_API_KEY`…
fn nom_secret(nom: &str) -> bool {
    let n = nom.trim_matches(['"', '\'']).to_ascii_lowercase();
    ["token", "password", "passwd", "passphrase", "secret", "apikey", "api-key", "api_key", "credential"].iter().any(|s| n.contains(s))
        || n.split(|c: char| !c.is_ascii_alphanumeric()).any(|m| ["auth", "authorization", "key", "pwd", "pass", "bearer", "jwt", "pat"].contains(&m)) && !n.contains("pass-through")
}

/// Un fichier de clé (`--key cert.pem`) n'est pas la clé.
fn fichier_de_cle(v: &str) -> bool {
    let v = v.trim_matches(['"', '\'']).to_ascii_lowercase();
    [".pem", ".key", ".crt", ".cer", ".pfx", ".p12", ".pub", ".json"].iter().any(|x| v.ends_with(x))
}

/// Valeur reconnaissable à sa forme : clés d'OpenAI, GitHub, GitLab, Slack, AWS, Google, npm, jeton JWT.
fn forme_de_secret(v: &str) -> bool {
    let v = v.trim_matches(['"', '\'']);
    ["sk-", "sk_", "rk_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "AKIA", "AIza", "npm_", "hf_", "eyJ"].iter().any(|p| v.len() > p.len() + 4 && v.starts_with(p))
}

/// `Server=x;Pwd=y;` et `Authorization: Bearer y` dans un seul argument.
fn masquer_dedans(a: &str) -> Option<String> {
    if let Some(i) = a.to_ascii_lowercase().find("bearer ") {
        return Some(format!("{}***", &a[..i + 7]));
    }
    if a.contains(';') && a.contains('=') {
        let l: Vec<String> = a.split(';').map(|m| m.split_once('=').filter(|(n, v)| !v.is_empty() && nom_secret(n)).map_or_else(|| m.to_string(), |(n, _)| format!("{n}=***"))).collect();
        return Some(l.join(";")).filter(|s| s != a);
    }
    // en-tête `X-Api-Key: y`
    a.split_once(": ").filter(|(n, _)| !n.contains(' ') && nom_secret(n)).map(|(n, _)| format!("{n}: ***"))
}

/// Ligne de commande sans ses secrets évidents : `--token x`, `--auth=x`, `https://nom:x@…`, `Pwd=x;`,
/// `Bearer x`, `sk-…`, et le mot de passe collé des outils MySQL (`-px`).
pub fn masquer(cmd: &str) -> String {
    let args = hunter::split_args(cmd);
    let outil = args.first().map(|a| crate::qol::game_key(a.trim_matches('"'))).unwrap_or_default();
    let outil = outil.trim_end_matches(".exe");
    let mysql = ["mysql", "mysqldump", "mysqladmin", "mysqlsh", "mariadb", "mariadb-dump"].contains(&outil);
    let mut suivant = false;
    let mut out: Vec<String> = Vec::new();
    for a in args {
        // `protocole://nom:secret@hôte` → (« protocole://nom », « hôte »)
        let adresse = a.split_once("://").and_then(|(p, r)| {
            let (id, hote) = r.split_once('@')?;
            let (nom, _) = id.split_once(':').filter(|_| !id.contains('/'))?;
            Some((format!("{p}://{nom}"), hote))
        });
        if std::mem::take(&mut suivant) && !a.starts_with('-') && !fichier_de_cle(a) {
            out.push("***".into());
        } else if let Some(m) = masquer_dedans(a) {
            out.push(m);
        } else if let Some((n, _)) = a.split_once('=').filter(|(n, v)| nom_secret(n) && !fichier_de_cle(v) || forme_de_secret(v)) {
            out.push(format!("{n}=***"));
        } else if let Some((avant, hote)) = adresse {
            out.push(format!("{avant}:***@{hote}"));
        } else if mysql && a.starts_with("-p") && a.len() > 2 {
            out.push("-p***".into());
        } else if forme_de_secret(a) {
            out.push("***".into());
        } else {
            suivant = a.starts_with('-') && nom_secret(a) || a.eq_ignore_ascii_case("bearer");
            out.push(a.to_string());
        }
    }
    out.join(" ")
}

/// La commande contient-elle un secret évident ?
pub fn contient_secret(cmd: &str) -> bool {
    masquer(cmd).contains("***")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lance(a: &[&str]) -> Option<i32> {
        commande(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn demandes_invalides() {
        assert_eq!(lance(&["--etat-dev"]), None);
        for a in [&["--port"][..], &["--port", "--json"], &["--port", "70000"], &["--port", "0"], &["--pourquoi", "abc"], &["--qui-utilise", r"C:\n-existe\pas"]] {
            assert_eq!(lance(a), Some(2), "{a:?}");
        }
        assert_eq!(lance(&["--pourquoi", "4294967294"]), Some(1));
    }

    #[test]
    fn secrets_masques() {
        assert_eq!(masquer("x --token abc --port 3"), "x --token *** --port 3");
        assert_eq!(masquer("x --api-key=abc -v"), "x --api-key=*** -v");
        assert_eq!(masquer("x postgres://moi:abc@hote/base"), "x postgres://moi:***@hote/base");
        assert_eq!(masquer("node serveur.js --port 3000"), "node serveur.js --port 3000");
        // formes qui passaient en clair jusqu'à la 0.10.0
        assert_eq!(masquer("x --auth BBB --key sk-CCC"), "x --auth *** --key ***");
        assert_eq!(masquer(r#"x "Server=h;Uid=moi;Pwd=DDD;" -v"#), r#"x "Server=h;Uid=moi;Pwd=***;" -v"#);
        assert_eq!(masquer(r#"curl -H "Authorization: Bearer EEE" http://h"#), r#"curl -H "Authorization: Bearer *** http://h"#);
        assert_eq!(masquer("x Bearer EEE --pass FFF"), "x Bearer *** --pass ***");
        assert_eq!(masquer(r"C:\bin\mysql.exe -umoi -pGGG base"), r"C:\bin\mysql.exe -umoi -p*** base");
        assert_eq!(masquer("x ghp_0123456789 CLE=sk-0123456789"), "x *** CLE=***");
        assert_eq!(masquer(r#"x -H "X-Api-Key: HHH""#), r#"x -H "X-Api-Key: ***"#);
        // et ce qui n'en est pas un
        for c in ["vite --https --key cert\\dev.pem --cert dev.crt", "node -p 1", "x --author moi --keep-alive 5 --keyboard fr", "git log --pretty=oneline"] {
            assert_eq!(masquer(c), c);
            assert!(!contient_secret(c), "{c}");
        }
    }

    #[test]
    fn port_et_pourquoi() {
        // un port que ce test ouvre lui-même, sur la boucle locale
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let n = l.local_addr().unwrap().port();
        let (v, code) = port(n);
        assert_eq!(code, 0);
        let p = &v["tcp"][0];
        assert_eq!(p["pid"], std::process::id());
        assert!(p["ports_tcp"].as_array().unwrap().iter().any(|x| x["port"] == n && x["local"] == true && x["toutes_interfaces"] == false));
        let (v, code) = pourquoi(std::process::id());
        assert_eq!(code, 0);
        let o = &v["processus"]["origine"];
        assert!(!o["ancetres"].as_array().unwrap().is_empty());
        assert!(sous(env!("CARGO_MANIFEST_DIR"), Path::new(o["dossier_travail"].as_str().unwrap())), "{o}");
        assert_eq!(o["projet"]["nom"], "vigie");
    }

    /// Fichier tenu ouvert, puis dossier de travail, par un processus jetable.
    #[test]
    fn qui_utilise_un_fichier_et_un_dossier() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("lookout-utilise-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sous")).unwrap();
        std::fs::write(d.join("sous").join("tenu.txt"), "x").unwrap();
        std::fs::write(d.join("libre.txt"), "x").unwrap();
        let mut c = crate::jetable("node").args(["-e", "require('fs').openSync('sous/tenu.txt','r');setTimeout(()=>{},30000)"]).current_dir(&d).spawn().unwrap();
        // node peut mettre plusieurs secondes à démarrer sur une machine chargée
        let tenu = d.join("sous").join("tenu.txt");
        for _ in 0..150 {
            if sys::utilisateurs_de(std::slice::from_ref(&tenu)).is_ok_and(|u| !u.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let s = |p: PathBuf| p.to_string_lossy().into_owned();
        let pids = |v: &Value| v["processus"].as_array().unwrap().iter().map(|p| p["pid"].as_u64().unwrap() as u32).collect::<Vec<_>>();
        let (v, code) = qui_utilise(&s(d.join("sous").join("tenu.txt")));
        assert_eq!((code, pids(&v)), (0, vec![c.id()]), "{v}");
        assert_eq!(qui_utilise(&s(d.join("libre.txt"))).1, 1);
        let (v, code) = qui_utilise(&s(d.clone()));
        assert!(code == 0 && pids(&v).contains(&c.id()), "{v}");
        let moi = v["processus"].as_array().unwrap().iter().find(|p| p["pid"] == c.id()).unwrap();
        assert_eq!(moi["raisons"], json!(["dossier de travail", "fichier ouvert"]));
        assert_eq!((v["complet"].as_bool(), v["fichiers_examines"].as_u64()), (Some(true), Some(2)));
        let _ = c.kill();
        let _ = c.wait();
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
#[test]
fn agents_ia_reconnus() {
    for c in [r"node C:\npm\node_modules\@openai\codex\bin\codex.js", "node C:/npm/node_modules/@openai/codex/bin/codex.js", r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js", "\"C:/x/claude.exe\" -p"] {
        assert!(hunter::is_ai_cmd(c), "{c}");
    }
    assert!(!hunter::is_ai_cmd(r"node C:\projets\codex-site\serveur.js"));
}
