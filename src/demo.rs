//! `VIGIE_DEMO=1` (captures de la documentation) : processus, ports, entrées de démarrage et
//! historique inventés. Rien n'est lu sur la machine : aucun vrai nom, chemin ni fenêtre.
use crate::sampler::{Key, Proc, Snapshot, Totals};
use crate::startup::{Entry, Source};
use crate::sys::Port;
use std::sync::Arc;
use std::time::Duration;

pub fn enabled() -> bool {
    std::env::var_os("VIGIE_DEMO").is_some()
}

const GB: u64 = 1 << 30;
const MB: u64 = 1 << 20;

/// (pid, parent, nom, chemin, ligne de commande, fenêtre, ports TCP, Mo, CPU %, inactif (s), session 0 ?)
type Row = (u32, u32, &'static str, &'static str, &'static str, &'static str, &'static [u16], u64, f32, f32, bool);
const ROWS: &[Row] = &[
    (4, 0, "System", "", "", "", &[], 1, 0.4, 0.0, true),
    (700, 0, "services.exe", r"C:\Windows\System32\services.exe", "", "", &[], 9, 0.0, 9e3, true),
    (812, 700, "svchost.exe", r"C:\Windows\System32\svchost.exe", r"C:\Windows\System32\svchost.exe -k netsvcs", "", &[], 48, 0.2, 0.0, true),
    (836, 700, "svchost.exe", r"C:\Windows\System32\svchost.exe", r"C:\Windows\System32\svchost.exe -k LocalService", "", &[], 21, 0.0, 600.0, true),
    (2210, 0, "vmmemWSL", "", "", "", &[], 2150, 0.0, 7400.0, true),
    (3100, 0, "explorer.exe", r"C:\Windows\explorer.exe", r"C:\Windows\explorer.exe", "Documents", &[], 142, 0.3, 0.0, false),
    (4120, 3100, "browser.exe", r"D:\Apps\Browser\browser.exe", r"D:\Apps\Browser\browser.exe", "Sourdough starter guide - Browser", &[], 410, 2.1, 0.0, false),
    (4144, 4120, "browser.exe", r"D:\Apps\Browser\browser.exe", r"D:\Apps\Browser\browser.exe --type=renderer", "", &[], 520, 3.4, 0.0, false),
    (4150, 4120, "browser.exe", r"D:\Apps\Browser\browser.exe", r"D:\Apps\Browser\browser.exe --type=renderer", "", &[], 260, 0.6, 0.0, false),
    (4166, 4120, "browser.exe", r"D:\Apps\Browser\browser.exe", r"D:\Apps\Browser\browser.exe --type=gpu-process", "", &[], 180, 1.2, 0.0, false),
    (4180, 4120, "browser.exe", r"D:\Apps\Browser\browser.exe", r"D:\Apps\Browser\browser.exe --type=utility", "", &[], 64, 0.0, 120.0, false),
    (5200, 3100, "editor.exe", r"D:\Apps\Editor\editor.exe", r"D:\Apps\Editor\editor.exe D:\Projects\weather-app", "forecast.ts - weather-app - Editor", &[], 690, 1.8, 0.0, false),
    (5240, 5200, "langserver.exe", r"D:\Apps\Editor\langserver.exe", r"D:\Apps\Editor\langserver.exe --stdio", "", &[], 310, 0.4, 0.0, false),
    (6010, 3100, "terminal.exe", r"D:\Apps\Terminal\terminal.exe", r"D:\Apps\Terminal\terminal.exe", "weather-app - Terminal", &[], 95, 0.1, 0.0, false),
    (6040, 6010, "cmd.exe", r"C:\Windows\System32\cmd.exe", r"cmd.exe /k npm run dev", "", &[], 6, 0.0, 30.0, false),
    (6077, 6040, "node.exe", r"D:\Tools\node\node.exe", r"node D:\Projects\weather-app\node_modules\vite\bin\vite.js --port 5173", "", &[5173], 186, 0.9, 0.0, false),
    (7300, 3100, "starfall.exe", r"D:\Games\Starfall Outpost\starfall.exe", r#""D:\Games\Starfall Outpost\starfall.exe" -windowed"#, "Starfall Outpost", &[], 3420, 18.5, 0.0, false),
    (7450, 3100, "music.exe", r"D:\Apps\Music\music.exe", r"D:\Apps\Music\music.exe", "Music", &[], 150, 0.5, 0.0, false),
    (7600, 3100, "notes.exe", r"D:\Apps\Notes\notes.exe", r"D:\Apps\Notes\notes.exe", "Groceries - Notes", &[], 72, 0.0, 40.0, false),
    (8100, 3100, "chatapp.exe", r"D:\Apps\Chat\chatapp.exe", r"D:\Apps\Chat\chatapp.exe --background", "", &[], 230, 0.0, 9600.0, false),
    (8820, 0, "node.exe", r"D:\Tools\node\node.exe", r"node D:\Projects\recipe-site\node_modules\vite\bin\vite.js --port 3000", "", &[3000], 240, 0.0, 11200.0, false),
    (8850, 8820, "esbuild.exe", r"D:\Projects\recipe-site\node_modules\esbuild\esbuild.exe", r"esbuild.exe --service=0.21.5 --ping", "", &[], 34, 0.0, 11200.0, false),
    (9010, 0, "python.exe", r"D:\Tools\python\python.exe", r"python -m http.server 8000 --directory D:\Projects\photo-tools\out", "", &[8000], 38, 0.0, 19800.0, false),
    (9300, 0, "dotnet.exe", r"D:\Tools\dotnet\dotnet.exe", r"dotnet watch run --project D:\Projects\budget-api", "", &[5080], 410, 0.0, 6100.0, false),
];

/// Captures (`--features capture`) : lignes inventées « chassées » par le nettoyage de la démo.
/// Rien de réel n'est touché : elles disparaissent seulement des mesures suivantes.
#[cfg(feature = "capture")]
static CHASSES: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
#[cfg(feature = "capture")]
static A_REFAIRE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "capture")]
pub fn retirer(pid: u32) {
    CHASSES.lock().unwrap().push(pid);
    A_REFAIRE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Surveillance de la démo : deux fuites et une alerte RAM inventées (rien de la machine).
pub fn surveillance(now: u64, procs: &[Proc], suivi: &mut crate::fuites::Suivi, alertes: &mut crate::alertes::Alertes) {
    use crate::alertes::{Alerte, Cause, Metrique};
    let cle = |pid: u32| procs.iter().find(|p| p.key.pid == pid).map_or(Key { pid, ctime: 1 }, |p| p.key);
    let serie = |depart: u64, par_ech: u64, n: u64| -> Vec<(u64, u64)> { (0..n).map(|i| (now - (n - 1 - i) * crate::fuites::PAS_S, (depart + i * par_ech + (i * 7919 % 13)) * MB)).collect() };
    suivi.injecter(cle(4144), "browser.exe", serie(520, 8, 110));
    suivi.injecter(cle(4150), "browser.exe", serie(260, 4, 110));
    suivi.injecter(cle(5240), "langserver.exe", serie(310, 3, 90));
    let cause = |nom: &str, go: f64, pid: u32, fenetre: bool, projet: Option<(&str, &str)>| Cause {
        nom: nom.into(),
        valeur: go * GB as f64,
        cles: vec![cle(pid)],
        fermable: true,
        fenetre,
        projet: projet.map(|(a, b)| (a.to_string(), b.to_string())),
    };
    alertes.injecter(Alerte {
        metrique: Metrique::Ram,
        valeur: 93.0,
        t: now - 240,
        causes: vec![cause("browser.exe", 2.4, 4144, true, None), cause("starfall.exe", 3.3, 7300, true, None), cause("dotnet.exe", 0.4, 9300, false, Some(("budget-api", r"D:\Projects\budget-api")))],
        chasseur: 600 * MB,
        differee: false,
    });
}

fn noise(i: u64, t: u64) -> f32 {
    let mut h = (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ t.wrapping_mul(0xBF58_476D_1CE4_E5B9)).wrapping_add(t);
    h ^= h >> 29;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    (h >> 40) as f32 / (1u64 << 24) as f32
}

fn snapshot(t: u64) -> Snapshot {
    let session = crate::sys::current_session();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    // capture : dates de création figées au 1er appel, sinon les clés (pid, création) changent à
    // chaque seconde et la confirmation « Nettoyer ? » ne retrouve plus ses fantômes
    #[cfg(feature = "capture")]
    let now = {
        static T0: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
        *T0.get_or_init(|| now)
    };
    let ft = |age: i64| (now - age + 11_644_473_600) * 10_000_000;
    let ctime = |pid: u32| ft(30_000 - pid as i64);
    let s = |x: &str| (!x.is_empty()).then(|| Arc::from(x));
    #[cfg(feature = "capture")]
    let chasses = CHASSES.lock().unwrap().clone();
    #[cfg(not(feature = "capture"))]
    let chasses: Vec<u32> = Vec::new();
    let liberes: u64 = ROWS.iter().filter(|r| chasses.contains(&r.0)).map(|r| r.7 * MB).sum();
    let procs: Vec<Proc> = ROWS
        .iter()
        .enumerate()
        .filter(|(_, r)| !chasses.contains(&r.0))
        .map(|(i, &(pid, ppid, name, path, cmd, win, ports, mb, cpu, idle, sys0))| {
            let wave = 0.6 + 0.8 * noise(i as u64, t);
            let mem = mb * MB + (noise(i as u64 + 99, t / 8) * mb as f32 * 0.03) as u64 * MB / 10;
            Proc {
                key: Key { pid, ctime: ctime(pid) },
                ppid,
                parent: (ppid != 0).then(|| Key { pid: ppid, ctime: ctime(ppid) }),
                name: Arc::from(name),
                path: s(path),
                cmd: s(cmd),
                session: if sys0 { 0 } else { session },
                threads: 4 + (mb / 20) as u32,
                handles: 120 + (mb * 3) as u32,
                base_prio: 8,
                suspended: false,
                cpu: if idle > 0.0 { 0.0 } else { cpu * wave },
                cpu_time: (30_000 - pid as i64) * 10_000_000,
                mem,
                commit: mem + mem / 4,
                peak_ws: mem + mem / 3,
                ws: mem + mem / 5,
                disk: if idle > 0.0 { 0.0 } else { (cpu * wave * 40_000.0) as f64 },
                gpu: if name == "starfall.exe" { 62.0 + 10.0 * noise(7, t) } else if name == "browser.exe" && cmd.contains("gpu") { 3.0 * wave } else { 0.0 },
                gpu_mem: if name == "starfall.exe" { 3 * GB } else { 0 },
                window: s(win),
                ports: ports.iter().map(|&port| Port { tcp: true, port, local_only: true, toutes: false }).collect(),
                idle_secs: idle,
                age_secs: (30_000 - pid) as f32,
                idle_min: false,
            }
        })
        .collect();
    let phase = t as f32 / 9.0;
    let cpu = 22.0 + 9.0 * phase.sin() + 6.0 * noise(1, t);
    let mem_total = 32 * GB;
    let mem_used = 15 * GB + (GB as f32 * (0.6 + 0.4 * (phase / 3.0).sin())) as u64 - liberes;
    let totals = Totals {
        cpu,
        mem_used,
        mem_total,
        commit: mem_used + 4 * GB,
        commit_limit: 40 * GB,
        standby: Some(7 * GB),
        gpu: 58.0 + 12.0 * (phase * 1.3).sin().abs() + 4.0 * noise(2, t),
        gpu_mem: 4 * GB,
        disk_read: 2.5e6 * (1.2 + (t as f64 / 6.0).sin() * (t as f64 / 17.0).cos()) + 4.0e5 * noise(3, t) as f64,
        disk_write: 1.2e6 * (1.1 + (t as f64 / 8.0).cos()) + 2.0e5 * noise(4, t) as f64,
        net_rx: 6.0e5 * (1.2 + (t as f64 / 5.0).sin() * (t as f64 / 23.0).sin()) + 1.0e5 * noise(5, t) as f64,
        net_tx: 9.0e4 * (1.3 + (t as f64 / 7.0).sin()) + 2.0e4 * noise(6, t) as f64,
        threads: 3412,
        handles: 128_904,
    };
    Snapshot { procs, totals, cost_ms: 1.2, ncpu: 16, parts: String::new(), fullscreen: false }
}

/// Remplace le thread d'échantillonnage : 110 mesures d'un coup (courbes déjà remplies), puis une toutes les 300 ms.
pub fn spawn(out: impl Fn(Arc<Snapshot>) + Send + 'static) {
    std::thread::spawn(move || {
        for t in 0.. {
            out(Arc::new(snapshot(t)));
            if t >= 110 {
                // capture : une ligne chassée ⇒ mesure immédiate (comme `sample_now` sur la vraie mesure)
                #[cfg(feature = "capture")]
                for _ in 0..15 {
                    if A_REFAIRE.swap(false, std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                #[cfg(not(feature = "capture"))]
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    });
}

pub fn startup() -> Vec<Entry> {
    let e = |name: &str, command: &str, source, enabled| Entry { name: name.into(), exe: crate::startup::exe_of(command), command: command.into(), source, enabled };
    vec![
        e("Browser", r#""D:\Apps\Browser\browser.exe" --no-startup-window"#, Source::UserRun, true),
        e("Chat", r#""D:\Apps\Chat\chatapp.exe" --background"#, Source::UserRun, true),
        e("Music", r"D:\Apps\Music\music.exe --minimized", Source::UserRun, true),
        e("Notes", r"D:\Apps\Notes\notes.exe", Source::UserFolder, true),
        e("CloudBox Sync", r#""D:\Apps\CloudBox\cloudbox.exe" /autostart"#, Source::MachineRun, false),
        e("Game Launcher", r#""D:\Games\Launcher\launcher.exe" -silent"#, Source::MachineRun32, false),
        e("Printer Helper", r"D:\Drivers\Printer\printhelper.exe", Source::CommonFolder, true),
    ]
}
