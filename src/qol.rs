//! Pistes QoL de Vigie (validées) :
//! - **V1** tuer par port (`:3000` dans la palette) ;
//! - **V2** sieste de projet : endormir / réveiller tous les processus d'un projet `C:\Dev\X` ;
//! - **V3** « il te manque X Go pour ce jeu » : pic de RAM retenu pour chaque jeu ;
//! - **V4** boîte noire : les 5 coupables de chaque instant de l'historique, même morts depuis.
//!
//! Tout se calcule sur l'instantané déjà mesuré chaque seconde : aucun appel système en plus.
use crate::sampler::{Key, Proc, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

// ---------- V4 : boîte noire ----------
/// Un coupable à un instant donné.
#[derive(Clone)]
pub struct Culprit {
    pub name: String,
    pub key: Key,
    pub value: f64,
}

/// Les 5 plus gros consommateurs d'une mesure, pour chaque ressource.
#[derive(Clone)]
pub struct Moment {
    pub at: Instant,
    pub cpu: Vec<Culprit>,
    pub mem: Vec<Culprit>,
    pub gpu: Vec<Culprit>,
    pub disk: Vec<Culprit>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Cpu,
    Mem,
    Gpu,
    Disk,
}

impl Moment {
    pub fn list(&self, m: Metric) -> &[Culprit] {
        match m {
            Metric::Cpu => &self.cpu,
            Metric::Mem => &self.mem,
            Metric::Gpu => &self.gpu,
            Metric::Disk => &self.disk,
        }
    }
}

fn top5(procs: &[Proc], f: impl Fn(&Proc) -> f64) -> Vec<Culprit> {
    // sélection partielle : O(n), pas de tri complet de ~400 processus
    let mut best: Vec<(f64, usize)> = Vec::with_capacity(6);
    for (i, p) in procs.iter().enumerate() {
        if p.key.pid <= 4 {
            continue;
        }
        let v = f(p);
        if v <= 0.0 {
            continue;
        }
        if best.len() < 5 || v > best[best.len() - 1].0 {
            let pos = best.iter().position(|b| v > b.0).unwrap_or(best.len());
            best.insert(pos, (v, i));
            best.truncate(5);
        }
    }
    best.into_iter().map(|(v, i)| Culprit { name: procs[i].name.to_string(), key: procs[i].key, value: v }).collect()
}

pub fn moment(snap: &Snapshot, at: Instant) -> Moment {
    let p = &snap.procs;
    Moment {
        at,
        cpu: top5(p, |x| x.cpu as f64),
        mem: top5(p, |x| x.mem as f64),
        gpu: top5(p, |x| x.gpu as f64),
        disk: top5(p, |x| x.disk),
    }
}

/// Anneau de la même taille que l'historique des graphiques.
pub fn push_moment(ring: &mut VecDeque<Moment>, m: Moment, cap: usize) {
    if ring.len() >= cap {
        ring.pop_front();
    }
    ring.push_back(m);
}

// ---------- V2 : sieste de projet ----------
#[derive(Clone, Debug)]
pub struct Project {
    /// « vigie »
    pub name: String,
    /// « C:\Dev\vigie »
    pub dir: String,
    pub keys: Vec<Key>,
    pub ram: u64,
    pub suspended: usize,
}

impl Project {
    /// Au moins un processus suspendu : « Réveiller » reste proposé même à moitié endormi.
    pub fn asleep(&self) -> bool {
        self.suspended > 0
    }
}

/// Même dossier ? Casse, `/` ou `\` et `\` final ignorés.
pub fn meme_dossier(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    !n(a).is_empty() && n(a) == n(b)
}

/// Dossier des projets quand Lookout n'est pas lui-même dans un dossier de projets.
pub const RACINE_HABITUELLE: &str = r"C:\Dev";

/// Dossier des projets : celui qui contient les applis, où qu'il soit.
pub fn racine_projets() -> String {
    socle::voisines::racine().map_or_else(|| RACINE_HABITUELLE.into(), |r| r.to_string_lossy().into_owned())
}

/// `C:\Dev\x\…` (dans un chemin ou une ligne de commande) → (« x », « C:\Dev\x »).
pub fn project_of(text: &str, root: &str) -> Option<(String, String)> {
    // ASCII seulement : la position trouvée dans `low` doit rester valable dans `text`
    // (to_lowercase peut changer la longueur en octets de certains caractères → panique au découpage)
    let low = text.to_ascii_lowercase();
    let r = root.trim_end_matches('\\').to_ascii_lowercase() + "\\";
    let i = low.find(&r)?;
    let rest = &text[i + r.len()..];
    let name: String = rest.chars().take_while(|c| !matches!(c, '\\' | '/' | '"' | ' ' | '\'')).collect();
    (!name.is_empty() && !name.starts_with('.')).then(|| (name.clone(), format!("{}\\{name}", root.trim_end_matches('\\'))))
}

/// Projet de chaque processus (nom, dossier), lu une fois : ni son chemin ni sa commande ne changent.
pub type Memoire = HashMap<Key, Option<(String, String)>>;

/// Projets en cours : processus de la session dont l'exe ou la ligne de commande est sous `root`.
/// Exclus : processus avec une fenêtre visible (l'éditeur, le jeu…), protégés, agents IA, Vigie et ses ancêtres.
pub fn projects(snap: &Snapshot, session: u32, root: &str, untouchable: &HashSet<Key>, memoire: &mut Memoire) -> Vec<Project> {
    let mut map: HashMap<String, Project> = HashMap::new();
    // même règle que le chasseur : jamais un arbre qui a une fenêtre visible. Exclus : le processus
    // s'il a une fenêtre ou si un descendant en a une, et aussi s'il descend d'un processus fenêtré
    // du même projet (suspendre l'enfant d'une app ouverte la figerait).
    let fenetres = arbres_fenetres(snap);
    let by: HashMap<Key, &Proc> = snap.procs.iter().map(|p| (p.key, p)).collect();
    memoire.retain(|k, _| by.contains_key(k));
    for p in &snap.procs {
        memoire.entry(p.key).or_insert_with(|| p.path.as_deref().and_then(|x| project_of(x, root)).or_else(|| project_of(p.cmd.as_deref().unwrap_or(""), root)));
    }
    let projet_de = |k: Key| memoire.get(&k).and_then(|x| x.as_ref());
    let meme = |a: Option<&(String, String)>, b: Option<&(String, String)>| a.zip(b).is_some_and(|(a, b)| a.0.eq_ignore_ascii_case(&b.0));
    for p in &snap.procs {
        if p.session != session || p.key.pid <= 4 || fenetres.contains(&p.key) || untouchable.contains(&p.key) {
            continue;
        }
        let mien = projet_de(p.key);
        let Some((name, dir)) = mien else { continue };
        let mut cur = p.parent;
        let mut parent_fenetre = false;
        while let Some(k) = cur {
            let Some(q) = by.get(&k) else { break };
            if !meme(projet_de(k), mien) {
                break;
            }
            if q.window.is_some() {
                parent_fenetre = true;
                break;
            }
            cur = q.parent;
        }
        if parent_fenetre {
            continue;
        }
        let n = p.name.to_ascii_lowercase();
        if crate::hunter::is_protected_name(&n) && n != "conhost.exe" {
            continue;
        }
        let cmd = p.cmd.as_deref().unwrap_or("");
        if crate::hunter::is_ai_cmd(cmd) {
            continue;
        }
        let e = map.entry(name.to_lowercase()).or_insert_with(|| Project { name: name.clone(), dir: dir.clone(), keys: Vec::new(), ram: 0, suspended: 0 });
        e.keys.push(p.key);
        e.ram += p.mem;
        if p.suspended {
            e.suspended += 1;
        }
    }
    let mut v: Vec<Project> = map.into_values().collect();
    // les endormis d'abord : ils n'ont presque plus de mémoire et disparaîtraient en bas de la liste
    v.sort_by(|a, b| b.asleep().cmp(&a.asleep()).then(b.ram.cmp(&a.ram)).then(a.dir.cmp(&b.dir)));
    v
}

/// Processus dont l'arbre (lui-même ou un descendant) a une fenêtre visible : leurs ancêtres
/// sont marqués en remontant depuis chaque fenêtre.
pub fn arbres_fenetres(snap: &Snapshot) -> HashSet<Key> {
    let by: HashMap<Key, &Proc> = snap.procs.iter().map(|p| (p.key, p)).collect();
    let mut out = HashSet::new();
    for p in snap.procs.iter().filter(|p| p.window.is_some()) {
        out.extend(ancestors(Some(p.key), |k| by.get(&k).and_then(|q| q.parent)));
    }
    out
}

/// Vigie et toute sa chaîne de parents (ne jamais endormir celui qui nous a lancés).
pub fn self_and_ancestors(snap: &Snapshot, self_pid: u32) -> HashSet<Key> {
    let by: HashMap<Key, &Proc> = snap.procs.iter().map(|p| (p.key, p)).collect();
    let start = snap.procs.iter().find(|p| p.key.pid == self_pid).map(|p| p.key);
    ancestors(start, |k| by.get(&k).and_then(|p| p.parent))
}

/// `start` et toute sa chaîne de parents (règle « intouchables » partagée par le chasseur,
/// la sieste de projet et `--couper-dev`).
pub fn ancestors(start: Option<Key>, parent: impl Fn(Key) -> Option<Key>) -> HashSet<Key> {
    let mut out = HashSet::new();
    let mut cur = start;
    while let Some(k) = cur {
        if !out.insert(k) {
            break;
        }
        cur = parent(k);
    }
    out
}

// ---------- Filtres de la recherche ----------
/// Mot de la recherche qui filtre au lieu de chercher un nom.
#[derive(Clone, Debug, PartialEq)]
pub enum Filtre {
    /// au moins, au plus (`>` ou `<`) ; mémoire en Mo sauf unité écrite
    Mesure(Metric, bool, f64),
    Projet(String),
    /// commencé mais pas fini (`cpu>`) : ne cache rien
    Incomplet,
}

/// `cpu>10`, `ram>500`, `ram>2go`, `gpu<5`, `projet:site`.
pub fn filtre(mot: &str) -> Option<Filtre> {
    if let Some(x) = ["projet:", "project:"].iter().find_map(|p| mot.strip_prefix(p)) {
        return Some(if x.is_empty() { Filtre::Incomplet } else { Filtre::Projet(x.to_lowercase()) });
    }
    let i = mot.find(['>', '<'])?;
    let m = match &mot[..i] {
        "cpu" => Metric::Cpu,
        "ram" | "mem" => Metric::Mem,
        "gpu" => Metric::Gpu,
        _ => return None,
    };
    let v = mot[i + 1..].trim_start_matches('=').replace(',', ".");
    let (nombre, unite) = v.split_at(v.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(v.len()));
    let Ok(n) = nombre.parse::<f64>() else { return Some(Filtre::Incomplet) };
    let n = match (m, unite) {
        (Metric::Mem, "g" | "go" | "gb") => n * (1u64 << 30) as f64,
        (Metric::Mem, _) => n * (1u64 << 20) as f64,
        _ => n,
    };
    Some(Filtre::Mesure(m, mot.as_bytes()[i] == b'>', n))
}

impl Filtre {
    pub fn garde(&self, p: &Proc, projet: Option<&str>) -> bool {
        match self {
            Filtre::Incomplet => true,
            Filtre::Projet(x) => projet.is_some_and(|n| n.to_lowercase().contains(x)),
            Filtre::Mesure(m, plus, n) => {
                let v = match m {
                    Metric::Cpu => p.cpu as f64,
                    Metric::Gpu => p.gpu as f64,
                    Metric::Disk => p.disk,
                    Metric::Mem => p.mem as f64,
                };
                if *plus { v >= *n } else { v <= *n }
            }
        }
    }
}

// ---------- V3 : pic de RAM des jeux ----------
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(default)]
pub struct GamePeak {
    /// nom affiché (description de l'exe, sinon nom de l'exe)
    pub name: String,
    /// pic de RAM privée de l'arbre du jeu (octets)
    pub peak: u64,
    /// pic de mémoire vidéo (octets), débordement en RAM compris
    pub vram: u64,
    /// dernière fois vu (secondes Unix)
    pub seen: u64,
    /// chemin complet de l'exe (pour retrouver un jeu par son dossier d'installation)
    pub path: String,
}

/// Dossiers où vivent les jeux (Steam, Epic, GOG, Riot, EA, Ubisoft, Xbox, Battle.net…).
pub fn is_game_path(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    const MARKS: &[&str] = &[
        "\\steamapps\\common\\",
        "\\epic games\\",
        "\\gog galaxy\\games\\",
        "\\gog games\\",
        "\\riot games\\",
        "\\ea games\\",
        "\\electronic arts\\",
        "\\ubisoft game launcher\\games\\",
        "\\xboxgames\\",
        "\\battle.net\\",
        "\\games\\",
    ];
    // les lanceurs eux-mêmes ne sont pas des jeux
    const NOT: &[&str] = &["launcher", "crashreport", "unitycrashhandler", "easyanticheat", "battleye", "redist", "helper", "webhelper", "epicgameslauncher", "riotclient", "eadesktop", "battle.net.exe", "agent.exe", "ultimate.exe"];
    let file = l.rsplit('\\').next().unwrap_or("");
    MARKS.iter().any(|m| l.contains(m)) && l.ends_with(".exe") && !NOT.iter().any(|n| file.contains(n))
}

/// Clé d'un jeu : nom de l'exe en minuscules.
pub fn game_key(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase()
}

/// Met à jour les pics avec les jeux en cours. Renvoie vrai si un pic a changé (à enregistrer), et le
/// chemin des jeux en cours.
pub fn track_games(snap: &Snapshot, peaks: &mut HashMap<String, GamePeak>, desc: impl Fn(&str) -> Option<String>) -> (bool, Vec<std::sync::Arc<str>>) {
    let mut en_cours = Vec::new();
    // RAM de l'arbre de chaque jeu (un jeu lance parfois des sous-processus)
    let mut kids: HashMap<Key, Vec<&Proc>> = HashMap::new();
    for p in &snap.procs {
        if let Some(par) = p.parent {
            kids.entry(par).or_default().push(p);
        }
    }
    let mut changed = false;
    let now = crate::journal::now();
    for p in &snap.procs {
        let Some(path) = p.path.as_deref() else { continue };
        if !is_game_path(path) {
            continue;
        }
        // seulement la racine du jeu (pas un enfant qui est aussi dans le dossier du jeu)
        if p.parent.and_then(|k| snap.procs.iter().find(|x| x.key == k)).and_then(|pp| pp.path.as_deref()).map(is_game_path).unwrap_or(false) {
            continue;
        }
        let deborde = snap.totals.vram_deborde();
        let video = |p: &Proc| p.gpu_mem + if deborde { p.gpu_part } else { 0 };
        let (mut ram, mut vram) = (p.mem, video(p));
        let mut stack: Vec<Key> = vec![p.key];
        let mut n = 0;
        while let Some(k) = stack.pop() {
            n += 1;
            if n > 200 {
                break;
            }
            for c in kids.get(&k).into_iter().flatten() {
                ram += c.mem;
                vram += video(c);
                stack.push(c.key);
            }
        }
        en_cours.extend(p.path.clone());
        let e = peaks.entry(game_key(path)).or_insert_with(|| GamePeak { name: p.name.trim_end_matches(".exe").to_string(), peak: 0, vram: 0, seen: now, path: String::new() });
        // la description de l'exe arrive après coup (lue sur un autre fil)
        if let Some(d) = desc(path).filter(|d| *d != e.name) {
            e.name = d;
            changed = true;
        }
        if e.path != path {
            e.path = path.to_string();
            changed = true;
        }
        // pic V3 = max(arbre mesuré à l'instant, pic de plage de travail de la racine tenu par le noyau) :
        // un pic bref entre deux mesures (10 s en plein écran) n'est pas perdu. Deux mesures de mémoire
        // résidente, comparables à la RAM disponible (pas de mémoire engagée, souvent bien plus haute).
        let ram = ram.max(p.peak_ws);
        if ram > e.peak {
            e.peak = ram;
            changed = true;
        }
        if vram > e.vram {
            e.vram = vram;
            changed = true;
        }
        // tenu en mémoire ; enregistré à la fin de la partie (voir `App::on_snapshot`)
        e.seen = now;
    }
    (changed, en_cours)
}

/// Jeu connu pour `arg` : nom ou chemin d'un exe, ou **dossier d'installation** (le plus gros pic
/// parmi les exe connus sous ce dossier, ex. `J:\SteamLibrary\steamapps\common\Cyberpunk 2077`).
/// Renvoie (clé de l'exe, pic).
pub fn find_game<'a>(peaks: &'a HashMap<String, GamePeak>, arg: &str) -> Option<(&'a String, &'a GamePeak)> {
    let k = game_key(arg);
    if let Some(e) = peaks.get_key_value(&k).or_else(|| peaks.get_key_value(&format!("{k}.exe"))) {
        return Some(e);
    }
    let dir = arg.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase() + "\\";
    if dir.len() < 4 {
        return None;
    }
    peaks.iter().filter(|(_, g)| g.path.to_lowercase().starts_with(&dir)).max_by_key(|(_, g)| g.peak)
}

/// Mémoire vidéo qu'il manque pour retrouver le pic du jeu. Pas de marge : un jeu remplit ce qu'on lui laisse.
pub fn manque_vram(pic: u64, totale: u64, utilisee: u64) -> u64 {
    pic.saturating_sub(totale.saturating_sub(utilisee))
}

/// Ce qu'il manque pour jouer : pic du jeu − RAM disponible (0 si ça passe).
pub fn missing(peak: u64, available: u64) -> u64 {
    // marge de 10 % : Windows et le pilote graphique prennent aussi leur part
    (peak + peak / 10).saturating_sub(available)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projets() {
        assert_eq!(project_of(r#""C:\Program Files\nodejs\node.exe" C:\Dev\Launcher\node_modules\vite\bin\vite.js"#, r"C:\Dev"), Some(("Launcher".into(), r"C:\Dev\Launcher".into())));
        assert_eq!(project_of(r"c:\dev\vigie\target\release\vigie.exe", r"C:\Dev"), Some(("vigie".into(), r"C:\Dev\vigie".into())));
        assert_eq!(project_of(r"C:\Windows\explorer.exe", r"C:\Dev"), None);
    }
    #[test]
    fn jeu_par_dossier() {
        let mut m = HashMap::new();
        m.insert("cyberpunk2077.exe".to_string(), GamePeak { name: "Cyberpunk 2077".into(), peak: 9 << 30, vram: 0, seen: 1, path: r"J:\SteamLibrary\steamapps\common\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe".into() });
        m.insert("redprelauncher.exe".to_string(), GamePeak { name: "x".into(), peak: 1 << 20, vram: 0, seen: 1, path: r"J:\SteamLibrary\steamapps\common\Cyberpunk 2077\REDprelauncher.exe".into() });
        assert_eq!(find_game(&m, r"j:\steamlibrary\steamapps\common\cyberpunk 2077\").map(|(k, _)| k.as_str()), Some("cyberpunk2077.exe"));
        assert_eq!(find_game(&m, "Cyberpunk2077.exe").map(|(_, g)| g.peak), Some(9 << 30));
        assert!(find_game(&m, r"J:\SteamLibrary\steamapps\common\Cyberpunk").is_none());
    }

    #[test]
    fn filtres_de_recherche() {
        assert_eq!(filtre("cpu>10"), Some(Filtre::Mesure(Metric::Cpu, true, 10.0)));
        assert_eq!(filtre("ram>1,5go"), Some(Filtre::Mesure(Metric::Mem, true, 1.5 * (1u64 << 30) as f64)));
        assert_eq!(filtre("mem<=500"), Some(Filtre::Mesure(Metric::Mem, false, 500.0 * (1u64 << 20) as f64)));
        assert_eq!((filtre("cpu>"), filtre("projet:")), (Some(Filtre::Incomplet), Some(Filtre::Incomplet)));
        assert_eq!((filtre("node"), filtre(":3000"), filtre("a>b")), (None, None, None));
        let mut p = crate::demo::proc_vide(8, "node.exe");
        (p.cpu, p.mem) = (12.0, 600 << 20);
        let g = |f: &str, projet| filtre(f).unwrap().garde(&p, projet);
        assert!(g("cpu>10", None) && g("ram>500", None) && !g("ram<500", None) && !g("gpu>1", None));
        assert!(g("projet:sit", Some("Recipe-Site")) && !g("projet:sit", Some("autre")) && !g("projet:sit", None));
    }

    /// Le nom lisible remplace celui de l'exe dès qu'il est connu.
    #[test]
    fn nom_du_jeu_appris_apres_coup() {
        let mut p = crate::demo::proc_vide(8, "starfall.exe");
        p.path = Some(std::sync::Arc::from(r"D:\Games\Starfall\starfall.exe"));
        let s = Snapshot { partiel: false, procs: vec![p], totals: Default::default(), cost_ms: 0.0, ncpu: 1, parts: String::new(), fullscreen: false };
        let mut m = HashMap::new();
        assert_eq!(track_games(&s, &mut m, |_| None).1.len(), 1);
        assert_eq!(m["starfall.exe"].name, "starfall");
        assert!(track_games(&s, &mut m, |_| Some("Starfall Outpost".into())).0);
        assert_eq!(m["starfall.exe"].name, "Starfall Outpost");
        assert!(!track_games(&s, &mut m, |_| Some("Starfall Outpost".into())).0);
    }

    #[test]
    fn jeux() {
        assert!(is_game_path(r"D:\SteamLibrary\steamapps\common\Cyberpunk 2077\bin\x64\Cyberpunk2077.exe"));
        assert!(!is_game_path(r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"));
        assert!(!is_game_path(r"C:\Program Files (x86)\Steam\steam.exe"));
        assert_eq!(missing(10 << 30, 12 << 30), 0);
        assert_eq!(missing(10 << 30, 10 << 30), 1 << 30);
        assert_eq!(manque_vram(7 << 30, 8 << 30, 2 << 30), 1 << 30);
        assert_eq!(manque_vram(5 << 30, 8 << 30, 2 << 30), 0);
        // débordement : carte pleine ET part en RAM anormale
        let t = |v: u64, p: u64| crate::sampler::Totals { vram_total: 8 << 30, vram: v << 20, vram_part: p << 20, ..Default::default() };
        assert!(t(7600, 900).vram_deborde());
        assert!(!t(7600, 300).vram_deborde(), "part partagée normale");
        assert!(!t(3000, 900).vram_deborde(), "il reste de la place sur la carte");
        assert!(!crate::sampler::Totals { vram: 9, vram_part: 1 << 30, ..Default::default() }.vram_deborde(), "taille inconnue");
    }
}

#[cfg(test)]
mod sieste_tests {
    use crate::app::{Action, App, Settings};
    /// Endort puis réveille un faux projet (node jetable sous C:\Dev\vigie\target), sans toucher à rien d'autre.
    #[test]
    fn endormir_reveiller_projet() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join("vigie-test-data");
        let _ = std::fs::create_dir_all(&dir);
        unsafe { std::env::set_var("VIGIE_DATA_DIR", &dir) };
        let js = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("tmp-sieste.js");
        std::fs::write(&js, "setInterval(()=>{},1e6)").unwrap();
        let mut child = crate::jetable("node").arg(&js).spawn().unwrap();
        let pid = child.id();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let t0 = std::time::Instant::now();
        let mut found = None;
        while t0.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            app.tick();
            found = app.projects.iter().find(|p| p.keys.iter().any(|k| k.pid == pid)).map(|p| p.dir.clone());
            if found.is_some() {
                break;
            }
        }
        let dir = found.expect("projet du node de test introuvable");
        assert!(super::meme_dossier(&dir, env!("CARGO_MANIFEST_DIR")), "{dir}");
        // le processus de test lui-même (sous C:\Dev\vigie\target) ne doit pas être dans le projet
        let me = std::process::id();
        assert!(!app.projects.iter().any(|p| p.keys.iter().any(|k| k.pid == me)));
        let suspended = |pid: u32| crate::sys::query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == pid).map(|r| r.suspended).unwrap_or(false);
        app.actions.push(Action::SleepProject(dir.clone()));
        app.apply_actions();
        app.wait_jobs(std::time::Duration::from_secs(10));
        assert!(suspended(pid), "node devrait être suspendu — {:?}", app.last_toast());
        app.actions.push(Action::WakeProject(dir));
        app.apply_actions();
        app.wait_jobs(std::time::Duration::from_secs(10));
        assert!(!suspended(pid), "node devrait être réveillé");
        // « Tout réveiller » : noté sur disque, retrouvé par un Lookout rouvert, oublié une fois réveillé
        let fige = |pid: u32| crate::travail::figes().iter().any(|k| k.pid == pid);
        assert!(!fige(pid));
        let k = app.snap.as_ref().unwrap().procs.iter().find(|p| p.key.pid == pid).unwrap().key;
        app.apply(Action::Suspend(vec![k], true));
        app.wait_jobs(std::time::Duration::from_secs(10));
        assert!(suspended(pid) && fige(pid));
        let mut neuf = App::new(&ctx, Settings::default());
        let t0 = std::time::Instant::now();
        while !neuf.a_reveiller.contains(&k) && t0.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            neuf.tick();
        }
        assert_eq!(neuf.a_reveiller, [k], "seulement ce que Lookout a suspendu");
        neuf.apply(Action::ToutReveiller);
        neuf.wait_jobs(std::time::Duration::from_secs(10));
        assert!(!suspended(pid) && !fige(pid));
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(js);
    }

    #[test]
    fn meme_dossier() {
        use super::meme_dossier as m;
        assert!(m(r"C:\Dev\vigie", "c:/dev/Vigie/"));
        assert!(m(r"C:\Dev\vigie\", r"C:\DEV\vigie"));
        assert!(!m(r"C:\Dev\vigie", r"C:\Dev\vigie2"));
        assert!(!m("", ""));
    }

    /// `--pause-projet` / `--reveil-projet` sur un node jetable : mêmes effets que l'interface, et
    /// un dossier inconnu renvoie 2 sans rien toucher.
    #[test]
    fn commandes_pause_et_reveil_de_projet() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let data = std::env::temp_dir().join("vigie-test-data");
        let _ = std::fs::create_dir_all(&data);
        unsafe { std::env::set_var("VIGIE_DATA_DIR", &data) };
        let js = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("tmp-pause-cli.js");
        std::fs::write(&js, "setInterval(()=>{},1e6)").unwrap();
        let mut child = crate::jetable("node").arg(&js).spawn().unwrap();
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_secs(3));
        let suspended = |pid: u32| crate::sys::query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == pid).map(|r| r.suspended).unwrap_or(false);
        let projet = env!("CARGO_MANIFEST_DIR");
        assert_eq!(crate::commande_projet(false, r"C:\Dev\n-existe-pas"), 2);
        assert_eq!(crate::commande_projet(true, ""), 2);
        assert_eq!(crate::commande_projet(true, r"C:\Windows"), 2, "un dossier hors de C:\\Dev n'est pas un projet");
        assert!(!suspended(pid), "rien touché par un refus");
        assert_eq!(crate::commande_projet(true, &projet.to_lowercase().replace('\\', "/")), 0);
        if !suspended(pid) {
            let a = crate::app_sans_fenetre();
            let _ = child.kill();
            panic!("node devrait être suspendu par --pause-projet : mesure {:?}, projets {:?}, racine {}", a.snap.as_ref().map(|s| s.procs.iter().find(|p| p.key.pid == pid).map(|p| (p.cmd.clone(), p.session, p.parent, p.window.clone()))), a.projects, a.s.dev_root);
        }
        assert_eq!(crate::commande_projet(false, projet), 0);
        assert!(!suspended(pid), "node devrait être repris par --reveil-projet");
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(js);
    }
}

#[cfg(test)]
mod famille_tests {
    use super::*;
    use crate::sampler::Totals;
    use std::sync::Arc;

    fn p(pid: u32, parent: Option<u32>, fen: bool) -> Proc {
        Proc {
            key: Key { pid, ctime: 1 },
            ppid: parent.unwrap_or(0),
            parent: parent.map(|x| Key { pid: x, ctime: 1 }),
            name: Arc::from("node.exe"),
            path: None,
            cmd: Some(Arc::from(r"node C:\Dev\appli\main.js")),
            session: 1,
            threads: 1,
            handles: 1,
            base_prio: 8,
            suspended: false,
            cpu: 0.0,
            cpu_time: 0,
            mem: 1 << 20,
            commit: 0,
            peak_ws: 0,
            ws: 0,
            disk: 0.0,
            gpu: 0.0,
            gpu_mem: 0, gpu_part: 0,
            window: fen.then(|| Arc::from("Appli")),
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

    /// Les enfants sans fenêtre d'une app ouverte ne sont pas endormis ; un projet sans fenêtre l'est.
    #[test]
    fn sieste_respecte_les_fenetres_de_la_famille() {
        let s = Snapshot {
            partiel: false,
            procs: vec![p(10, None, true), p(11, Some(10), false), p(12, Some(11), false), p(20, None, false), p(21, Some(20), false)],
            totals: Totals::default(),
            cost_ms: 0.0,
            ncpu: 1,
            parts: String::new(),
            fullscreen: false,
        };
        // un seul processus endormi : en tête, et « Réveiller » proposé
        let mut deux = Snapshot { partiel: false, procs: s.procs.clone(), totals: Totals::default(), cost_ms: 0.0, ncpu: 1, parts: String::new(), fullscreen: false };
        let mut petit = p(30, None, false);
        petit.cmd = Some(Arc::from(r"node C:\Dev\petit\main.js"));
        petit.mem = 1;
        let mut autre = petit.clone();
        autre.key.pid = 31;
        petit.suspended = true;
        deux.procs.extend([petit, autre]);
        let mut lus = Memoire::new();
        let pr = projects(&deux, 1, r"C:\Dev", &HashSet::new(), &mut lus);
        assert_eq!((pr[0].name.as_str(), pr[0].asleep(), pr[0].keys.len()), ("petit", true, 2));
        let pr = projects(&s, 1, r"C:\Dev", &HashSet::new(), &mut lus);
        assert_eq!(lus.len(), s.procs.len(), "les processus terminés sont oubliés");
        let pids: Vec<u32> = pr.iter().flat_map(|x| x.keys.iter().map(|k| k.pid)).collect();
        assert!(!pids.contains(&11) && !pids.contains(&12) && !pids.contains(&10), "{pids:?}");
        assert!(pids.contains(&20) && pids.contains(&21), "{pids:?}");
    }
}
