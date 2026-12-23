//! État de l'application : réglages, mesures reçues, lignes affichées, actions.
use crate::hunter::{self, Fix, Ghost};
use crate::sampler::{self, Cmd, Key, Proc, Snapshot};
use crate::sys::{self, Prio};
use socle::theme::{self, Palette};
use socle::tr;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

pub const HIST: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum View {
    #[default]
    Procs,
    Hunter,
    Perf,
    Startup,
    Watch,
    Ports,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Col {
    Name,
    Pid,
    Status,
    Cpu,
    Mem,
    Disk,
    Gpu,
    GpuMem,
    Ports,
    Threads,
}

impl Col {
    pub fn label(self) -> &'static str {
        match self {
            Col::Name => tr!("Nom"),
            Col::Pid => "PID",
            Col::Status => tr!("Statut"),
            Col::Cpu => tr!("Processeur"),
            Col::Mem => tr!("Mémoire"),
            Col::Disk => tr!("E/S"),
            Col::Gpu => "GPU",
            Col::GpuMem => tr!("Mém. GPU"),
            Col::Ports => "Ports",
            Col::Threads => "Threads",
        }
    }
    pub fn width(self) -> f32 {
        match self {
            Col::Name => 0.0,
            Col::Pid => 64.0,
            Col::Status => 124.0,
            Col::Cpu => 86.0,
            Col::Mem => 92.0,
            Col::Disk => 92.0,
            Col::Gpu => 64.0,
            Col::GpuMem => 86.0,
            Col::Ports => 110.0,
            Col::Threads => 70.0,
        }
    }
    pub const OPTIONAL: [Col; 9] = [Col::Pid, Col::Status, Col::Cpu, Col::Mem, Col::Disk, Col::Gpu, Col::GpuMem, Col::Ports, Col::Threads];
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// ancien thème (avant le socle v0.2.1) : lu une fois pour le convertir en `apparence.theme`
    #[serde(skip_serializing)]
    pub dark: Option<bool>,
    pub view: View,
    pub tree: bool,
    pub sort: Col,
    pub asc: bool,
    pub interval_ms: u64,
    pub gpu: bool,
    pub cols: Vec<Col>,
    pub details: bool,
    pub hide_system: bool,
    pub confirm_kill: bool,
    pub whitelist: Vec<String>,
    pub window: Option<(f32, f32)>,
    /// coin haut gauche de la fenêtre, en pixels (rouverte au même endroit, sur le même écran)
    pub place: Option<(i32, i32)>,
    pub agrandie: bool,
    /// toujours devant les autres fenêtres
    pub devant: bool,
    pub side_w: f32,
    pub game_kill: bool,
    pub game_purge: bool,
    /// mettre en veille (vider la RAM sans fermer) les apps en arrière-plan
    pub game_trim: bool,
    pub game_power: bool,
    /// ancien emplacement du plan à restaurer : lu une fois pour migrer vers mode-jeu.json, jamais réécrit
    #[serde(skip_serializing)]
    pub prev_power: Option<String>,
    /// historique de la recherche (autocomplétion)
    pub search_history: socle::autocomplete::History,
    /// V3 : pic de RAM de chaque jeu (clé = nom de l'exe)
    pub game_peaks: HashMap<String, crate::qol::GamePeak>,
    /// V2 : dossier des projets de dev
    pub dev_root: String,
    /// "fr", "en", ou "" = langue de Windows
    pub langue: String,
    /// habillage du socle : thème, fond d'image, verre, accent
    pub apparence: socle::theme::Apparence,
    /// raccourcis modifiés (id → texte de `Raccourci::texte`, null = aucun) ; absent = défaut
    pub raccourcis: std::collections::BTreeMap<String, Option<String>>,
    /// mises à jour (vérification automatique, dernière vérification)
    pub maj: socle::ui::maj::Reglages,
    /// surveillance : applis ignorées (noms d'exe), pour les fuites comme pour les alertes
    pub surv_ignore: Vec<String>,
    pub fuites_on: bool,
    /// alerte RAM / CPU : seuil en % (0 = désactivée)
    pub alerte_ram: u32,
    pub alerte_cpu: u32,
    /// durée au-dessus du seuil avant d'alerter (minutes)
    pub alerte_min: u32,
    /// délai avant de ré-alerter (minutes)
    pub alerte_delai: u32,
    /// alerte quand la mémoire vidéo déborde dans la RAM
    pub alerte_vram: bool,
    /// vue Ports : montrer aussi ce qui n'est pas un outil de dev
    pub ports_tous: bool,
    /// liste regroupée par programme, comme le Gestionnaire de Windows 11 (prend le pas sur `tree`)
    pub par_appli: bool,
    /// programmes (noms d'exe) toujours mis en mode efficacité tant que Lookout tourne
    pub eco_regles: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            dark: None,
            view: View::Procs,
            tree: true,
            sort: Col::Mem,
            asc: false,
            interval_ms: 1000,
            gpu: true,
            cols: vec![Col::Status, Col::Cpu, Col::Mem, Col::Disk, Col::Gpu, Col::Ports],
            details: true,
            hide_system: false,
            confirm_kill: true,
            whitelist: Vec::new(),
            window: None,
            place: None,
            agrandie: false,
            devant: false,
            side_w: 210.0,
            game_kill: true,
            game_purge: true,
            game_trim: true,
            game_power: true,
            prev_power: None,
            search_history: Default::default(),
            game_peaks: HashMap::new(),
            dev_root: crate::qol::racine_projets(),
            langue: String::new(),
            apparence: Default::default(),
            raccourcis: Default::default(),
            maj: Default::default(),
            surv_ignore: Vec::new(),
            fuites_on: true,
            alerte_ram: 90,
            alerte_cpu: 95,
            alerte_min: 3,
            alerte_delai: 30,
            alerte_vram: true,
            ports_tous: false,
            par_appli: false,
            eco_regles: Vec::new(),

        }
    }
}

/// Mises à jour : releases de `Desarrh/lookout`, zip « windows-x64 » contenant `Lookout.exe`.
pub const UPDATER: socle::update::Updater = socle::update::Updater { repo: "Desarrh/lookout", current: env!("CARGO_PKG_VERSION"), asset_suffix: "windows-x64.zip", exe_name: Some("Lookout.exe") };

/// Nom de l'appli pour cette session (`%APPDATA%\<nom>`, `%LOCALAPPDATA%\<nom>`, crash, instance) :
/// « Lookout », ou « Vigie » tant que l'ancienne instance tourne ou que la copie a échoué.
pub static NOM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn nom() -> &'static str {
    NOM.get_or_init(|| resoudre_nom(false))
}

/// Test sans essai de migration (`SOCLE_RENOMMAGE=1`) : jamais les dossiers de l'utilisateur.
fn test_seul() -> bool {
    cfg!(test) || (socle::testmode::enabled() && std::env::var_os("SOCLE_RENOMMAGE").is_none())
}

/// `cli` : commandes sans fenêtre (Ultimate, `--set-taskmgr`) : pas d'attente, l'ancien nom tant
/// qu'une instance « Vigie » tourne.
pub fn resoudre_nom(cli: bool) -> &'static str {
    if test_seul() {
        return "LookoutTest";
    }
    if cli && socle::instance::tourne("Vigie") {
        return "Vigie";
    }
    socle::instance::renommage("Vigie", "Lookout")
}

impl Settings {
    /// `%APPDATA%\Lookout`, ou `VIGIE_DATA_DIR` (tests : ne jamais toucher aux réglages ni au journal de l'utilisateur).
    pub fn dir() -> Option<std::path::PathBuf> {
        if let Some(d) = std::env::var_os("VIGIE_DATA_DIR") {
            return Some(std::path::PathBuf::from(d));
        }
        // fenêtre de test sans dossier choisi : jamais les vrais réglages (règle n° 0)
        if test_seul() {
            return Some(std::env::temp_dir().join("LookoutTest"));
        }
        crate::sys::appdata().map(|d| d.join(nom()))
    }
    fn path() -> Option<std::path::PathBuf> {
        Self::dir().map(|d| d.join("settings.json"))
    }
    pub fn load() -> Settings {
        Self::lire().0
    }
    /// Réglages, et ce qu'il faut dire si la lecture s'est mal passée (socle : rien n'est perdu, un
    /// fichier abîmé est gardé à côté).
    pub fn lire() -> (Settings, Option<String>) {
        let (mut s, lecture): (Settings, _) = Self::path().map_or_else(|| (Settings::default(), socle::settings::Lecture::Absent), |p| socle::settings::lire_de(&p));
        // valeur d'office des versions précédentes : suit maintenant le dossier des applis
        if crate::qol::meme_dossier(&s.dev_root, crate::qol::RACINE_HABITUELLE) {
            s.dev_root = crate::qol::racine_projets();
        }
        (s, lecture.message())
    }
    /// Modifiés à la main pendant que Lookout tourne : repris au retour sur la fenêtre.
    pub fn relire(&mut self) -> bool {
        Self::path().is_some_and(|p| socle::settings::relire_de(&p, self))
    }
    pub fn save(&self) {
        if let Some(p) = Self::path() {
            let _ = socle::settings::save_to(&p, self);
        }
    }
}

/// Historique circulaire (une valeur par mesure, `NaN` = pas mesuré cette fois). Les dates sont dans
/// `Hists::temps` : la dernière valeur de chaque historique va avec la dernière date.
#[derive(Clone, Default)]
pub struct Hist(pub VecDeque<f32>);

impl Hist {
    pub fn push(&mut self, v: f32) {
        if self.0.len() >= HIST {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }
    pub fn max(&self) -> f32 {
        self.0.iter().copied().fold(0.0, f32::max)
    }
}

#[derive(Default)]
pub struct Hists {
    pub cpu: Hist,
    pub mem: Hist,
    pub gpu: Hist,
    pub disk: Hist,
    pub net: Hist,
    /// mémoire vidéo dédiée et partagée, en Go
    pub vram: Hist,
    pub vram_part: Hist,
    pub temps: VecDeque<std::time::Instant>,
}

#[derive(Clone, Copy, Default)]
pub struct Agg {
    pub cpu: f32,
    pub mem: u64,
    pub disk: f64,
    pub gpu: f32,
    pub gpu_mem: u64,
    pub count: usize,
}

#[derive(Clone)]
pub struct Row {
    pub idx: usize,
    pub depth: u16,
    pub has_kids: bool,
    pub open: bool,
    /// totaux de l'arbre quand il est replié
    pub agg: Option<Agg>,
    /// ligne qui additionne tous les processus d'un programme (`idx` : son processus principal)
    pub groupe: Option<Key>,
}

impl Row {
    pub fn cle(&self, procs: &[Proc]) -> Key {
        self.groupe.unwrap_or_else(|| procs[self.idx].key)
    }
}

/// PID réservé aux lignes de groupe (Windows ne donne que des multiples de 4).
const PID_GROUPE: u32 = u32::MAX;

/// Clé stable de la ligne qui regroupe un programme.
pub fn cle_groupe(nom: &str) -> Key {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    nom.hash(&mut h);
    Key { pid: PID_GROUPE, ctime: h.finish() as i64 }
}

pub enum Confirm {
    Kill { keys: Vec<Key>, tree: bool, names: String },
    /// figer plusieurs processus d'un coup
    Suspend { keys: Vec<Key>, names: String },
    /// fermer Lookout alors que des projets sont endormis : personne d'autre ne les réveillera
    Quitter,
    /// nettoyage du chasseur : rien ne part sans ce « oui »
    Clean(Vec<Key>),
    /// mode jeu (il termine les fantômes sûrs) : même règle
    Game,
    /// redémarrer l'Explorateur : ses fenêtres et ses copies s'arrêtent
    Explorateur,
}


pub enum Action {
    Kill(Vec<Key>, bool),
    KillNow(Vec<Key>, bool),
    Close(Vec<Key>),
    /// refuse les processus protégés et demande au-delà d'un seul, puis `SuspendNow`
    Suspend(Vec<Key>, bool),
    SuspendNow(Vec<Key>, bool),
    Priority(Vec<Key>, Prio),
    Focus(Key),
    OpenLocation(Key),
    Copy(String),
    Select(Key),
    /// demande une confirmation, puis `CleanNow`
    Clean(Vec<Key>),
    CleanNow(Vec<Key>),
    Whitelist(String),
    Unwhitelist(String),
    GameMode,
    GameExit,
    Elevate,
    TaskmgrToggle,
    /// recopie l'exe en cours dans Program Files (UAC)
    TaskmgrUpdate,
    SampleNow,
    SetView(View),
    WebSearch(String),
    Trim(Vec<Key>),
    /// V1 : terminer ce qui écoute sur ce port
    KillPort(u16),
    /// V2 : endormir / réveiller un projet (dossier)
    SleepProject(String),
    WakeProject(String),
    /// reprendre tout ce que Lookout a suspendu
    ToutReveiller,
    /// ouvrir un programme (« Exécuter… »)
    Executer(String),
    /// demande avant, si l'Explorateur tourne
    Explorateur,
    /// le vrai Gestionnaire des tâches, quand Lookout le remplace
    GestionnaireWindows,
    /// oublier le pic d'un jeu (clé : nom de l'exe)
    OublierJeu(String),
    StartupToggle(usize, bool),
    StartupRefresh,
    /// surveillance : ne plus signaler cette appli (nom d'exe)
    IgnoreApp(String),
    UnignoreApp(String),
    DismissAlert(usize),
    /// rouvrir un serveur de dev coupé par Lookout (nom, commande)
    Relancer(String, Box<crate::relance::Relance>),
    OuvrirPort(u16),
    /// mode efficacité de Windows
    Eco(Vec<Key>, bool),
    /// règle « toujours en efficacité » pour ce programme (nom d'exe)
    EcoRegle(String, bool),
}

/// Textes d'un processus en minuscules, pour la recherche et le tri par nom.
pub struct Low {
    pub name: String,
    pub title: String,
    pub cmd: String,
    pub desc: String,
}

impl Low {
    fn of(p: &Proc, icons: &HashMap<Arc<str>, IconEntry>) -> Low {
        Low {
            name: p.name.to_lowercase(),
            title: p.window.as_deref().unwrap_or("").to_lowercase(),
            cmd: p.cmd.as_deref().unwrap_or("").to_lowercase(),
            desc: p.path.as_deref().and_then(|pa| icons.get(pa)).and_then(|e| e.desc.as_deref()).unwrap_or("").to_lowercase(),
        }
    }
}

pub struct IconEntry {
    pub tex: Option<egui::TextureHandle>,
    pub desc: Option<String>,
}

/// Réveil de la boucle d'événements à chaque mesure (posé par `main`).
pub type Waker = Arc<std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>>;

pub struct App {
    pub waker: Waker,
    pub ctx: egui::Context,
    pub s: Settings,
    pub pal: Palette,
    pub snap: Option<Arc<Snapshot>>,
    rx: Receiver<Arc<Snapshot>>,
    cmd: Sender<Cmd>,
    pub hist: Hists,
    pub phist: HashMap<Key, (Hist, Hist)>,
    pub rows: Vec<Row>,
    pub rows_dirty: bool,
    /// ordre affiché au moment où la souris est entrée dans la liste (pas de lignes qui sautent)
    pub rank: HashMap<Key, usize>,
    pub freeze: bool,
    pub by_key: HashMap<Key, usize>,
    pub selected: HashSet<Key>,
    pub cursor: Option<Key>,
    pub anchor: Option<Key>,
    pub scroll_to_cursor: bool,
    pub filter: String,
    pub focus_search: bool,
    pub collapsed: HashSet<Key>,
    /// regroupement par programme : processus de chaque ligne de groupe, et groupes dépliés
    pub groupes: HashMap<Key, Vec<Key>>,
    pub groupes_ouverts: HashSet<Key>,
    /// processus mis en efficacité par Lookout, et processus déjà comparés aux règles
    pub eco: HashSet<Key>,
    eco_vus: HashSet<Key>,
    /// « Pourquoi ça tourne ? » : calculé à la demande
    pub origines: crate::vue_ports::Origines,
    pub ghosts: Vec<Ghost>,
    /// cases cochées ou décochées à la main ; les autres suivent « sûr » (voir `coche`)
    pub checked: HashMap<Key, bool>,
    /// l'utilisateur a répondu à `Confirm::Quitter` : la fenêtre se ferme après cette image
    pub quitter: bool,
    pub toasts: socle::ui::Toasts,
    pub confirm: Option<Confirm>,
    pub palette: socle::ui::Palette,
    /// recherche : autocomplétion floue (historique + noms, descriptions, ports en cours)
    pub search_ac: socle::autocomplete::Autocomplete,
    pub search_field: socle::ui::AutoField,
    /// empreinte (processus + icônes connues) des derniers candidats d'autocomplétion
    cand_fp: u64,
    /// minuscules de chaque processus (index = celui de `snap.procs`), calculées une fois par
    /// mesure et seulement si une recherche ou le tri par nom en a besoin
    lower: Vec<Low>,
    lower_ok: bool,
    /// V. Démarrage : RAM actuelle par exe de démarrage (calculée à la mesure, pas à l'image)
    pub startup_ram: HashMap<String, (u64, usize)>,
    pub help: bool,
    /// fenêtre « Apparence » (habillage du socle)
    pub apparence_ouverte: bool,
    /// fenêtre « Raccourcis » (éditeur) et raccourcis réglables en vigueur
    pub raccourcis_ouverts: bool,
    pub rac: Vec<socle::ui::raccourcis::Entree>,
    /// habillage du socle : thème, fond, verre, accent (identité VIGIE)
    pub hab: socle::theme::Habillage,
    /// plan d'alimentation actif (nom, déjà au maximum), relu au plus toutes les 30 s
    pub power: Option<(std::time::Instant, String, bool)>,
    pub game_active: bool,
    pub elevated: bool,
    pub taskmgr: bool,
    /// Ctrl+Maj+Échap ouvre encore une vieille copie au lieu de ce Lookout (voir `sys::passerelle`)
    pub taskmgr_stale: bool,
    taskmgr_stale_told: bool,
    pub icons: HashMap<Arc<str>, IconEntry>,
    icon_tx: Sender<Arc<str>>,
    icon_rx: Receiver<(Arc<str>, Option<egui::ColorImage>, Option<String>)>,
    pub actions: Vec<Action>,
    pub session: u32,
    pub self_pid: u32,
    pub last_frame_ms: f32,
    /// images dessinées (VIGIE_TRACE_IMAGES) et dernière dizaine de secondes écrite
    pub images: u64,
    pub images_dix: u64,
    pub minimized: bool,
    /// une app est en plein écran (jeu, vidéo) : on traite les mesures sans dessiner
    pub fullscreen: bool,
    /// app en plein écran sur un autre écran que Lookout, qui reste donc visible : on dessine
    pub ailleurs: bool,
    /// jeux en cours (chemins)
    jeux: Vec<Arc<str>>,
    /// mode sans fenêtre (--avant-jeu) : un processus resté inactif pendant toute la fenêtre de mesure
    /// est considéré inactif depuis son lancement
    pub headless: bool,
    /// octets libérés par le dernier mode jeu (sortie JSON de --avant-jeu)
    pub game_freed: u64,
    pub startup: Option<Vec<crate::startup::Entry>>,
    pub docker: crate::docker::Shared,
    docker_tx: std::sync::mpsc::Sender<bool>,
    docker_on: bool,
    /// projet de chaque processus, déjà calculé
    pub projets_lus: crate::qol::Memoire,
    /// « Fermer proprement » demandé : processus, nom, quand
    fermetures: Vec<(Key, String, std::time::Instant)>,
    /// suspendus par Lookout et toujours suspendus
    pub a_reveiller: Vec<Key>,
    /// nombre de suspendus à la dernière mesure : la liste ci-dessus n'est relue que s'il change
    nb_suspendus: Option<usize>,
    /// fantômes déjà nettoyés ces 7 derniers jours, revenus depuis
    pub revenus: HashSet<Key>,
    /// l'utilisateur est dans une autre fenêtre
    discret: bool,
    udp: bool,
    pub journal: Vec<crate::journal::Rec>,
    /// V4 : les 5 coupables de chaque mesure de l'historique
    pub blackbox: VecDeque<crate::qol::Moment>,
    /// V4 : instant épinglé par un clic sur un graphique (ressource, index dans l'anneau)
    pub bb_pin: Option<(crate::qol::Metric, usize)>,
    /// V2 : projets en cours sous `dev_root`
    pub projects: Vec<crate::qol::Project>,
    /// travaux longs en cours sur un thread (nettoyage, mode jeu)
    job_tx: Sender<crate::travail::Fini>,
    job_rx: Receiver<crate::travail::Fini>,
    pub busy: usize,
    peaks_saved: std::time::Instant,
    /// lancement : horloge de la surveillance
    pub t0: std::time::Instant,
    pub suivi: crate::fuites::Suivi,
    pub alertes: crate::alertes::Alertes,
    /// une alerte vient d'apparaître : faire clignoter la barre des tâches (jamais de focus pris)
    pub attention: bool,
    /// mises à jour : recherche, installation, bloc, pastille, bandeau (socle)
    pub maj: socle::ui::maj::MiseAJour,
    /// Copper ne doit pas fermer Lookout tant qu'un travail sur des processus est en cours
    occupe: Option<socle::copper::Occupe>,
    releve_saved: std::time::Instant,
}

impl App {
    pub fn new(ctx: &egui::Context, s: Settings) -> App {
        // gras réel et Segoe UI Black (chiffre principal du chasseur), comme la maquette « Chasse »
        theme::install_fonts_with(ctx, theme::FontOptions { bold: true, ..Default::default() });
        theme::install_display(ctx);
        let mut s = s;
        // ancien bouton soleil / lune : converti une fois en thème de l'habillage
        if let Some(d) = s.dark.take() {
            if s.apparence.theme.is_none() {
                s.apparence.theme = Some(if d { theme::ModeTheme::Sombre } else { theme::ModeTheme::Clair });
            }
        }
        // fond jamais choisi : celui de la maquette « Chasse » (fond fourni avec Windows), sinon uni.
        // Jamais si un thème a été reçu (`aspect`) : son fond, ou son absence, est celui de l'utilisateur.
        if s.apparence.fond.is_none() && s.apparence.aspect.is_none() {
            let img = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join(r"Web\Wallpaper\ThemeC\img28.jpg");
            if img.is_file() {
                use socle::theme::fond::{Cadrage, Fond, Source};
                s.apparence.fond = Some(Fond { source: Source::Image { chemin: img }, flou: 0.35, voile: 0.15, verre: 0.6, exact: false, flou_verre: 1.0, cadrage: Cadrage::Remplir, ancre: [0.5, 0.55] });
                if s.apparence.accent == theme::ModeAccent::Image {
                    s.apparence.accent = theme::ModeAccent::Appli;
                }
            }
        }
        // espacements de Vigie posés avant l'habillage : la densité (Apparence) part de ceux-ci
        ctx.all_styles_mut(|st| {
            st.spacing.item_spacing = egui::vec2(8.0, 6.0);
            st.spacing.button_padding = egui::vec2(10.0, 5.0);
            st.interaction.tooltip_delay = 0.35;
        });
        let mut hab = theme::Habillage::new(ctx, theme::identite::VIGIE, s.apparence.clone(), true);
        hab.set_dossier_cache(nom());
        if socle::testmode::enabled() || std::env::var_os("VIGIE_CAPTURE").is_some() {
            // règle n° 0 : pas d'écriture dans le cache des fonds de la vraie appli
            if test_seul() || std::env::var_os("VIGIE_CAPTURE").is_some() {
                hab.set_dossier_cache("LookoutTest");
            }
            let d = std::env::temp_dir().join("LookoutTest");
            hab.set_dossier_socle(d.join("Socle"));
            hab.set_fichier_centre(d.join("niveau-ecran.txt"));
        }
        let rac = crate::ui::raccourcis(&s);
        let pal = *hab.palette();
        let (tx, rx) = std::sync::mpsc::channel();
        let c2 = ctx.clone();
        let waker: Waker = Arc::new(std::sync::OnceLock::new());
        let w2 = waker.clone();
        let (job_tx, job_rx) = std::sync::mpsc::channel();
        let c4 = ctx.clone();
        let (docker, docker_tx) = crate::docker::spawn(move || c4.request_repaint());
        let out = move |snap| {
            let _ = tx.send(snap);
            // fenêtre réduite : egui ne relaie plus les demandes de dessin, la boucle est réveillée directement
            match w2.get() {
                Some(w) => w(),
                None => c2.request_repaint(),
            }
        };
        let cmd = if crate::demo::enabled() {
            crate::demo::spawn(out);
            std::sync::mpsc::channel().0
        } else {
            sampler::spawn(Duration::from_millis(s.interval_ms), s.gpu, out)
        };
        // Icônes et descriptions des exe, chargées à la demande hors du thread d'interface.
        let (icon_tx, irx) = std::sync::mpsc::channel::<Arc<str>>();
        let (itx, icon_rx) = std::sync::mpsc::channel();
        let c3 = ctx.clone();
        let large = ctx.pixels_per_point() > 1.3;
        std::thread::Builder::new()
            .name("icones".into())
            .spawn(move || {
                while let Ok(path) = irx.recv() {
                    let img = sys::exe_icon(&path, large).map(|(w, h, px)| egui::ColorImage::from_rgba_unmultiplied([w, h], &px));
                    let desc = crate::winfo::description(&path);
                    if itx.send((path, img, desc)).is_err() {
                        break;
                    }
                    c3.request_repaint_after(Duration::from_millis(30));
                }
            })
            .ok();
        crate::travail::EtatJeu::migrer(s.prev_power.take());
        let game_active = crate::travail::EtatJeu::load().actif;
        if let Ok(v) = std::env::var("VIGIE_VIEW") {
            s.view = match v.as_str() { "hunter" => View::Hunter, "perf" => View::Perf, "startup" => View::Startup, "watch" => View::Watch, "ports" => View::Ports, _ => View::Procs };
        }
        App {
            ctx: ctx.clone(),
            pal,
            snap: None,
            rx,
            cmd,
            hist: Hists::default(),
            phist: HashMap::new(),
            rows: Vec::new(),
            rows_dirty: true,
            rank: HashMap::new(),
            freeze: false,
            by_key: HashMap::new(),
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            scroll_to_cursor: false,
            filter: String::new(),
            focus_search: false,
            collapsed: HashSet::new(),
            groupes: HashMap::new(),
            groupes_ouverts: HashSet::new(),
            eco: HashSet::new(),
            eco_vus: HashSet::new(),
            origines: Default::default(),
            ghosts: Vec::new(),
            checked: HashMap::new(),
            quitter: false,
            toasts: Default::default(),
            confirm: None,
            palette: Default::default(),
            search_ac: socle::autocomplete::Autocomplete::new(s.search_history.clone()),
            search_field: Default::default(),
            cand_fp: 0,
            lower: Vec::new(),
            lower_ok: false,
            startup_ram: HashMap::new(),
            help: false,
            apparence_ouverte: false,
            raccourcis_ouverts: false,
            rac,
            hab,
            power: None,
            game_active,
            elevated: sys::is_elevated(),
            taskmgr: sys::taskmgr_replaced(),
            taskmgr_stale: !test_seul() && !crate::demo::enabled() && sys::passerelle_a_poser(),
            taskmgr_stale_told: false,
            icons: HashMap::new(),
            icon_tx,
            icon_rx,
            actions: Vec::new(),
            session: sys::current_session(),
            self_pid: std::process::id(),
            last_frame_ms: 0.0,
            images: 0,
            images_dix: 0,
            minimized: false,
            fullscreen: false,
            ailleurs: false,
            jeux: Vec::new(),
            headless: false,
            waker,
            game_freed: 0,
            startup: None,
            docker,
            docker_tx,
            docker_on: false,
            projets_lus: Default::default(),
            fermetures: Vec::new(),
            a_reveiller: Vec::new(),
            nb_suspendus: None,
            revenus: HashSet::new(),
            discret: false,
            udp: false,
            journal: if crate::demo::enabled() { crate::demo::journal() } else { crate::journal::load(30) },
            blackbox: VecDeque::new(),
            bb_pin: None,
            projects: Vec::new(),
            job_tx,
            job_rx,
            busy: 0,
            peaks_saved: std::time::Instant::now(),
            t0: std::time::Instant::now(),
            suivi: Default::default(),
            alertes: Default::default(),
            attention: false,
            maj: socle::ui::maj::MiseAJour::new(UPDATER, s.maj.clone()),
            occupe: None,
            releve_saved: std::time::Instant::now(),
            s,
        }
    }

    /// Raccourci (palette) vers le thème de l'habillage.
    pub fn set_dark(&mut self, d: bool) {
        self.hab.set_mode_theme(&self.ctx, if d { theme::ModeTheme::Sombre } else { theme::ModeTheme::Clair });
        self.pal = *self.hab.palette();
    }

    /// Début d'image : fond prêt, thème de Windows suivi, palette du moment.
    pub fn debut_image(&mut self, ctx: &egui::Context) {
        if self.maj.debut(ctx) {
            self.s.maj = self.maj.reglages.clone();
            self.s.save();
        }
        // « occupé » tant qu'un nettoyage ou le mode jeu travaille sur des processus
        if (self.busy > 0) != self.occupe.is_some() {
            self.occupe = (self.busy > 0).then(socle::copper::Occupe::nouveau);
        }
        self.hab.debut(ctx);
        self.pal = *self.hab.palette();
    }

    /// Enregistre l'apparence quand l'habillage l'a changée (Ctrl+K, fenêtre Apparence).
    pub fn garder_apparence(&mut self) {
        if self.hab.modifie() {
            self.s.apparence = self.hab.apparence.clone();
            self.s.save();
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>, err: bool) {
        if err { self.toasts.error(msg) } else { self.toasts.ok(msg) }
        self.ctx.request_repaint();
    }

    /// Dernier message affiché (mode sans fenêtre : résumé imprimé sur stdout).
    pub fn last_toast(&self) -> Option<String> {
        self.toasts.current().map(|t| t.msg.clone())
    }

    pub fn set_background(&mut self, b: bool) {
        if b != self.minimized {
            self.minimized = b;
            let _ = self.cmd.send(Cmd::Background(b));
        }
    }

    /// L'utilisateur est-il dans une autre fenêtre ?
    pub fn set_discret(&mut self, b: bool) {
        if b != self.discret {
            self.discret = b;
            let _ = self.cmd.send(Cmd::Discret(b));
        }
    }

    /// Lookout est-il visible à côté d'une app en plein écran sur un autre écran ?
    pub fn set_ailleurs(&mut self, b: bool) {
        if b != self.ailleurs {
            self.ailleurs = b;
            let _ = self.cmd.send(Cmd::Ailleurs(b));
        }
    }

    /// Durée couverte par la largeur d'un graphique (s) : plus que d'habitude si des mesures ont été espacées.
    pub fn duree_graphique(&self) -> f32 {
        let vu = self.hist.temps.front().zip(self.hist.temps.back()).map_or(0.0, |(a, b)| b.duration_since(*a).as_secs_f32());
        vu.max(HIST as f32 * self.s.interval_ms as f32 / 1000.0)
    }

    pub fn set_interval(&mut self, ms: u64) {
        self.s.interval_ms = ms;
        let _ = self.cmd.send(Cmd::Interval(Duration::from_millis(ms)));
    }

    pub fn set_gpu(&mut self, on: bool) {
        self.s.gpu = on;
        let _ = self.cmd.send(Cmd::Gpu(on));
    }

    pub fn proc(&self, k: Key) -> Option<&Proc> {
        let snap = self.snap.as_ref()?;
        self.by_key.get(&k).and_then(|&i| snap.procs.get(i))
    }

    pub fn icon(&mut self, path: &Arc<str>) -> Option<&IconEntry> {
        if !self.icons.contains_key(path) {
            self.icons.insert(path.clone(), IconEntry { tex: None, desc: None });
            if !crate::demo::enabled() {
                let _ = self.icon_tx.send(path.clone());
            }
        }
        self.icons.get(path)
    }

    /// Réception des mesures et des icônes (appelé à chaque image).
    pub fn tick(&mut self) {
        while let Ok((path, img, desc)) = self.icon_rx.try_recv() {
            let tex = img.map(|im| self.ctx.load_texture(format!("ico:{path}"), im, egui::TextureOptions::LINEAR));
            self.icons.insert(path, IconEntry { tex, desc });
        }
        if !self.taskmgr_stale_told && self.taskmgr_stale {
            self.taskmgr_stale_told = true;
            self.toast(tr!("Copie du Gestionnaire ancienne : Ctrl+K"), true);
        }
        while let Ok(f) = self.job_rx.try_recv() {
            self.job_done(f);
        }
        let mut latest = None;
        while let Ok(s) = self.rx.try_recv() {
            // démo : chaque mesure compte (courbes remplies d'un coup)
            if crate::demo::enabled() {
                self.on_snapshot(s);
            } else {
                latest = Some(s);
            }
        }
        if let Some(snap) = latest {
            self.on_snapshot(snap);
        }
        if !self.headless && !self.minimized {
            self.suivre_origines();
        }
        let udp = self.s.details && self.cursor.is_some() && self.s.view == View::Procs;
        if udp != self.udp {
            self.udp = udp;
            let _ = self.cmd.send(Cmd::Udp(udp));
        }
    }

    fn on_snapshot(&mut self, snap: Arc<Snapshot>) {
        self.fullscreen = snap.fullscreen;
        if snap.partiel {
            // ni chemins ni commandes : la liste s'affiche, rien d'autre n'est calculé
            if !self.headless {
                self.by_key = snap.procs.iter().enumerate().map(|(i, p)| (p.key, i)).collect();
                self.snap = Some(snap);
                self.rows_dirty = true;
            }
            return;
        }
        let snap = if self.headless {
            // deux mesures seulement : au mieux une estimation (≈). « Sûr » vient du relevé (`calme_secs`).
            let procs = snap.procs.iter().cloned().map(|mut p| {
                if p.idle_secs >= 1.0 {
                    p.idle_secs = p.idle_secs.max(p.age_secs);
                    p.idle_min = true;
                }
                p
            });
            Arc::new(Snapshot { partiel: false, procs: procs.collect(), totals: snap.totals.clone(), cost_ms: snap.cost_ms, ncpu: snap.ncpu, parts: snap.parts.clone(), fullscreen: snap.fullscreen })
        } else {
            snap
        };
        let t = &snap.totals;
        let quand = {
            let n = std::time::Instant::now();
            // démo : 110 mesures d'un coup, comme si elles étaient espacées d'une seconde
            if crate::demo::enabled() { self.hist.temps.back().map_or(n - Duration::from_secs(110), |d| *d + Duration::from_secs(1)).min(n) } else { n }
        };
        if self.hist.temps.len() >= HIST {
            self.hist.temps.pop_front();
        }
        self.hist.temps.push_back(quand);
        // pas mesuré : un trou dans la courbe, pas une ligne plate inventée
        let mesure = |v: f32| if t.repete { f32::NAN } else { v };
        self.hist.cpu.push(t.cpu);
        self.hist.mem.push(t.mem_used as f32 / t.mem_total.max(1) as f32 * 100.0);
        self.hist.gpu.push(mesure(t.gpu));
        self.hist.disk.push(mesure((t.disk_read + t.disk_write) as f32));
        self.hist.net.push(mesure((t.net_rx + t.net_tx) as f32));
        self.hist.vram.push((t.vram as f64 / (1u64 << 30) as f64) as f32);
        self.hist.vram_part.push((t.vram_part as f64 / (1u64 << 30) as f64) as f32);
        self.by_key = snap.procs.iter().enumerate().map(|(i, p)| (p.key, i)).collect();
        for p in &snap.procs {
            let e = self.phist.entry(p.key).or_default();
            e.0.push(p.cpu);
            e.1.push(p.mem as f32);
        }
        self.phist.retain(|k, _| self.by_key.contains_key(k));
        // les lignes de groupe sont vérifiées par `rebuild_rows`
        self.selected.retain(|k| k.pid == PID_GROUPE || self.by_key.contains_key(k));
        self.collapsed.retain(|k| self.by_key.contains_key(k));
        self.eco.retain(|k| self.by_key.contains_key(k));
        self.eco_vus.retain(|k| self.by_key.contains_key(k));
        self.origines.oublier_morts(|k| self.by_key.contains_key(k));
        if self.cursor.is_some_and(|k| k.pid != PID_GROUPE && !self.by_key.contains_key(&k)) {
            self.cursor = None;
        }
        let docker_on = snap.procs.iter().any(|p| p.name.eq_ignore_ascii_case("com.docker.backend.exe"));
        if docker_on != self.docker_on {
            self.docker_on = docker_on;
            let _ = self.docker_tx.send(docker_on);
        }
        let containers = if docker_on { self.docker.lock().map(|d| d.containers.clone()).unwrap_or_default() } else { Vec::new() };
        let cx = hunter::Context { session: self.session, self_pid: self.self_pid, whitelist: &self.s.whitelist, docker: &containers };
        self.ghosts = hunter::hunt(&snap, &cx);
        self.revenus = self.ghosts.iter().filter(|g| self.deja_chasse(g)).map(|g| g.key).collect();
        let nb = snap.procs.iter().filter(|p| p.suspended).count();
        if self.nb_suspendus.replace(nb) != Some(nb) {
            let figes = if nb == 0 { HashSet::new() } else { crate::travail::figes() };
            self.a_reveiller = snap.procs.iter().filter(|p| p.suspended && figes.contains(&p.key)).map(|p| p.key).collect();
        }
        self.fermetures.retain(|(k, _, t)| t.elapsed() < Duration::from_secs(60) && self.by_key.contains_key(k));
        // un choix tient tant que le processus vit, même s'il sort un moment de la liste
        let alive: HashSet<Key> = self.ghosts.iter().map(|g| g.key).collect();
        self.checked.retain(|k, _| alive.contains(k) || self.by_key.contains_key(k));
        // Debug (captures) : VIGIE_SELECT=nom.exe sélectionne ce processus, VIGIE_PALETTE=texte ouvre la palette.
        if self.cursor.is_none() {
            if let Ok(n) = std::env::var("VIGIE_SELECT") {
                if let Some(p) = snap.procs.iter().filter(|p| p.name.eq_ignore_ascii_case(&n)).max_by_key(|p| p.mem) {
                    let k = if self.s.par_appli { cle_groupe(&p.name) } else { p.key };
                    self.cursor = Some(k);
                    self.selected = [k].into_iter().collect();
                }
            }
        }
        if !self.palette.is_open() && self.hist.cpu.0.len() == 2 {
            if std::env::var_os("VIGIE_REPLIER").is_some() {
                self.snap = Some(snap.clone());
                self.replier_tout(true);
            }
            if std::env::var_os("VIGIE_GAME").is_some() {
                self.confirm = Some(Confirm::Game);
            }
            // captures : `VIGIE_APPARENCE` / `VIGIE_RACCOURCIS` ouvrent ces fenêtres
            if std::env::var_os("VIGIE_APPARENCE").is_some() {
                self.apparence_ouverte = true;
            }
            if std::env::var_os("VIGIE_RACCOURCIS").is_some() {
                self.raccourcis_ouverts = true;
            }
            if std::env::var_os("VIGIE_BB").is_some() {
                self.bb_pin = Some((crate::qol::Metric::Mem, 0));
            }
            if let Some(q) = std::env::var_os("VIGIE_PALETTE") {
                // socle 0.1.3 : saisie pré-remplie (« 1 » = palette vide)
                let q = q.to_string_lossy().into_owned();
                if q == "1" { self.palette.open() } else { self.palette.open_with(q) }
            }
        }
        // V4 boîte noire, V2 projets, V3 pics des jeux (tout depuis l'instantané, ~µs)
        if self.bb_pin.is_some() && self.blackbox.len() >= HIST {
            // l'anneau glisse : l'instant épinglé recule d'un cran
            self.bb_pin = self.bb_pin.and_then(|(m, i)| i.checked_sub(1).map(|i| (m, i)));
        }
        crate::qol::push_moment(&mut self.blackbox, crate::qol::moment(&snap, quand), HIST);
        let untouchable = crate::qol::self_and_ancestors(&snap, self.self_pid);
        self.projects = crate::qol::projects(&snap, self.session, &self.s.dev_root, &untouchable, &mut self.projets_lus);
        if !self.headless {
            self.surveiller(&snap, &untouchable);
            self.appliquer_eco(&snap, &untouchable);
        }
        let icons = &self.icons;
        let desc = |path: &str| icons.get(path).and_then(|e| e.desc.clone()).filter(|d| !d.is_empty());
        let (change, jeux) = crate::qol::track_games(&snap, &mut self.s.game_peaks, desc);
        // aussi à la fin d'une partie : « vu à » n'est tenu qu'en mémoire pendant qu'on joue
        let finie = self.jeux.iter().any(|j| !jeux.contains(j));
        if (finie || change && self.peaks_saved.elapsed() > Duration::from_secs(30)) && !self.headless {
            self.s.save();
            self.peaks_saved = std::time::Instant::now();
        }
        // nom lisible d'un nouveau jeu : lu sur le fil des icônes, même si sa ligne n'est pas affichée
        if !self.headless {
            for j in &jeux {
                if !self.jeux.contains(j) {
                    self.icon(j);
                }
            }
        }
        self.jeux = jeux;
        // candidats d'autocomplétion : reconstruits seulement si les processus (ou les descriptions
        // connues, ou les ports) ont changé
        let mut fp: u64 = self.icons.len() as u64;
        for p in &snap.procs {
            fp = fp.wrapping_mul(31).wrapping_add(p.key.pid as u64 ^ p.key.ctime as u64 ^ p.ports.len() as u64);
        }
        if fp != self.cand_fp && !self.headless && !self.minimized {
            self.cand_fp = fp;
            let mut cands: Vec<String> = Vec::with_capacity(snap.procs.len() + 32);
            for p in &snap.procs {
                cands.push(p.name.to_string());
                if let Some(d) = p.path.as_ref().and_then(|pa| self.icons.get(pa)).and_then(|e| e.desc.clone()) {
                    cands.push(d);
                }
                cands.extend(p.ports.iter().filter(|x| x.tcp).map(|x| format!(":{}", x.port)));
            }
            cands.sort();
            cands.dedup();
            self.search_ac.set_candidates(cands);
        }
        if self.startup.is_some() && self.s.view == View::Startup {
            self.startup_ram = crate::startup::ram_table(self.startup.as_deref().unwrap_or(&[]), &snap.procs);
        }
        // relevé d'inactivité toutes les 5 min (et à la fermeture) : survit à un plantage
        if !self.headless && self.releve_saved.elapsed() > Duration::from_secs(300) {
            crate::journal::Releve::save(&snap.procs);
            self.releve_saved = std::time::Instant::now();
        }
        self.lower_ok = false;
        self.snap = Some(snap);
        self.rows_dirty = true;
    }

    /// Nettoyé il y a moins de 7 jours, et relancé depuis ?
    fn deja_chasse(&self, g: &Ghost) -> bool {
        const DE_1601_A_1970: i64 = 11_644_473_600;
        let ne = (g.key.ctime / 10_000_000 - DE_1601_A_1970).max(0) as u64;
        let limite = crate::journal::now().saturating_sub(7 * 86_400);
        self.journal.iter().any(|r| r.t > limite && r.t < ne && (r.what == "chassé" || r.what == "tué") && r.name.eq_ignore_ascii_case(&g.name))
    }

    /// Prié de se fermer il y a plus de 5 s, et toujours là avec sa fenêtre.
    pub fn tetu(&self) -> Option<(Key, String)> {
        self.fermetures.iter().find(|(k, _, t)| t.elapsed() > Duration::from_secs(5) && self.proc(*k).is_some_and(|p| p.window.is_some())).map(|(k, n, _)| (*k, n.clone()))
    }

    /// Peut-on mettre ce processus en efficacité ? Jamais un processus protégé, système ou un agent IA.
    pub fn eco_permis(&self, p: &Proc, intouchables: &HashSet<Key>) -> bool {
        p.session == self.session && !crate::alertes::protege(p, intouchables)
    }

    /// Règles « toujours en efficacité » : chaque processus n'est comparé qu'une fois, à son apparition.
    fn appliquer_eco(&mut self, snap: &Snapshot, intouchables: &HashSet<Key>) {
        if self.s.eco_regles.is_empty() {
            return;
        }
        for p in &snap.procs {
            if self.eco_vus.insert(p.key) && self.s.eco_regles.iter().any(|r| r.eq_ignore_ascii_case(&p.name)) && self.eco_permis(p, intouchables) && (crate::demo::enabled() || sys::set_eco(p.key.pid, p.key.ctime, true).is_ok()) {
                self.eco.insert(p.key);
            }
        }
    }

    /// Met ces processus en efficacité (ou les en sort). Renvoie (faits, refusés, première erreur).
    fn changer_eco(&mut self, keys: &[Key], on: bool) -> (usize, usize, Option<String>) {
        let Some(snap) = self.snap.clone() else { return (0, 0, None) };
        let intouchables = crate::qol::self_and_ancestors(&snap, self.self_pid);
        let (mut n, mut refuses, mut err) = (0, 0, None);
        for k in keys {
            let Some(p) = self.proc(*k) else { continue };
            if !self.eco_permis(p, &intouchables) {
                refuses += 1;
                continue;
            }
            match sys::set_eco(k.pid, k.ctime, on) {
                Ok(()) => {
                    n += 1;
                    if on { self.eco.insert(*k) } else { self.eco.remove(k) };
                }
                Err(e) => err = err.or(Some(e)),
            }
        }
        (n, refuses, err)
    }

    /// Fuites et alertes : appelé à chaque mesure, presque gratuit entre deux prises (voir les tests).
    fn surveiller(&mut self, snap: &Snapshot, intouchables: &HashSet<Key>) {
        use crate::alertes::{Alerte, Metrique, Reglages};
        let now = self.horloge();
        if self.s.fuites_on {
            self.suivi.observer(now, &snap.procs);
        }
        let demo = crate::demo::enabled();
        if demo && self.suivi.fuites.is_empty() && self.alertes.histo.is_empty() {
            crate::demo::surveillance(now, &snap.procs, &mut self.suivi, &mut self.alertes);
            // captures : VIGIE_MAJ=dispo (pastille) ou encours (bandeau d'avancement), version inventée
            if let Some(m) = std::env::var_os("VIGIE_MAJ") {
                use socle::update::{Etape, Etat, Release};
                let r = Release { version: "9.9.9".into(), tag: "v9.9.9".into(), url: String::new(), page: String::new(), notes: String::new(), sha256: String::new() };
                let etat = if m == "encours" { Etat::EnCours { etape: Etape::Telechargement, part: 0.4 } } else { Etat::Repos };
                self.maj.montrer(Some(r), etat, false);
            }
        }
        let t = &snap.totals;
        let ram = t.mem_used as f32 / t.mem_total.max(1) as f32 * 100.0;
        let r = Reglages { ram_seuil: self.s.alerte_ram, cpu_seuil: self.s.alerte_cpu, vram: self.s.alerte_vram, duree_s: self.s.alerte_min.clamp(1, 30) as u64 * 60, delai_s: self.s.alerte_delai.clamp(5, 240) as u64 * 60 };
        let silence = self.game_active || snap.fullscreen;
        let chasseur: u64 = self.ghosts.iter().filter(|g| g.safe).map(|g| g.ram).sum();
        let (ignore, projets) = (&self.s.surv_ignore, &self.projects);
        let deborde = t.vram_deborde();
        // démo : son alerte inventée ne suit aucune mesure
        if demo {
            return;
        }
        self.alertes.evaluer(now, ram, t.cpu, deborde, silence, &r, |m| {
            let causes = crate::alertes::causes(&snap.procs, m, ignore, intouchables, projets, 3);
            (!causes.is_empty()).then(|| Alerte { metrique: m, valeur: if m == Metrique::Vram { (t.vram_part as f64 / (1u64 << 30) as f64) as f32 } else { 0.0 }, t: 0, causes, chasseur: if m == Metrique::Ram { chasseur } else { 0 }, differee: false })
        });
        if std::mem::take(&mut self.alertes.nouvelle) {
            self.attention = true;
        }
    }

    pub fn sample_now(&self) {
        let _ = self.cmd.send(Cmd::Now);
    }

    // ---------- Lignes affichées ----------
    pub fn rebuild_rows(&mut self) {
        self.rows_dirty = false;
        let Some(snap) = self.snap.clone() else { return };
        let procs = &snap.procs;
        let q = self.filter.trim().to_lowercase();
        let visible = |p: &Proc| !(self.s.hide_system && (p.session == 0 || p.key.pid <= 4));
        if (!q.is_empty() || self.s.sort == Col::Name) && !self.lower_ok {
            self.lower = procs.iter().map(|p| Low::of(p, &self.icons)).collect();
            self.lower_ok = true;
        }
        let lower = &self.lower;
        let by_key = &self.by_key;
        // « cpu>10 », « projet:x » filtrent ; les autres mots cherchent
        let (mut filtres, mut mots) = (Vec::new(), Vec::new());
        for w in q.split_whitespace() {
            match crate::qol::filtre(w) {
                Some(f) => filtres.push(f),
                None => mots.push(w),
            }
        }
        let projets_lus = &self.projets_lus;
        let low = |p: &Proc| by_key.get(&p.key).and_then(|&i| lower.get(i));
        let matches = |p: &Proc| -> bool {
            if q.is_empty() {
                return true;
            }
            if let Some(port) = q.strip_prefix(':') {
                return p.ports.iter().any(|x| x.port.to_string().starts_with(port));
            }
            if !filtres.iter().all(|f| f.garde(p, projets_lus.get(&p.key).and_then(|x| x.as_ref()).map(|x| x.0.as_str()))) {
                return false;
            }
            let Some(l) = low(p) else { return false };
            mots.iter().all(|&w| {
                socle::fuzzy::score(&l.name, w).is_some()
                    || (!l.desc.is_empty() && (socle::fuzzy::score(&l.desc, w).is_some() || l.desc.contains(w)))
                    || p.key.pid.to_string() == w
                    || l.title.contains(w)
                    || (w.len() >= 3 && l.cmd.contains(w))
            })
        };
        let sort = self.s.sort;
        let asc = self.s.asc;
        let freeze = self.freeze && !self.rank.is_empty();
        let rank = &self.rank;
        let cmp = |a: &Proc, b: &Proc, aa: Option<&Agg>, ba: Option<&Agg>| -> std::cmp::Ordering {
            use std::cmp::Ordering;
            if freeze {
                let ra = rank.get(&a.key).copied().unwrap_or(usize::MAX);
                let rb = rank.get(&b.key).copied().unwrap_or(usize::MAX);
                return ra.cmp(&rb).then(a.key.pid.cmp(&b.key.pid));
            }
            let num = |p: &Proc, g: Option<&Agg>| -> f64 {
                match sort {
                    Col::Cpu => g.map(|g| g.cpu).unwrap_or(p.cpu) as f64,
                    Col::Mem => g.map(|g| g.mem).unwrap_or(p.mem) as f64,
                    Col::Disk => g.map(|g| g.disk).unwrap_or(p.disk),
                    Col::Gpu => g.map(|g| g.gpu).unwrap_or(p.gpu) as f64,
                    Col::GpuMem => g.map(|g| g.gpu_mem).unwrap_or(p.gpu_mem) as f64,
                    Col::Pid => p.key.pid as f64,
                    Col::Threads => p.threads as f64,
                    Col::Ports => p.ports.len() as f64,
                    Col::Status => (p.fige as u8 * 4 + p.suspended as u8 * 2 + p.window.is_some() as u8) as f64,
                    Col::Name => 0.0,
                }
            };
            let o = if sort == Col::Name {
                low(a).map(|l| l.name.as_str()).cmp(&low(b).map(|l| l.name.as_str()))
            } else {
                num(a, aa).partial_cmp(&num(b, ba)).unwrap_or(Ordering::Equal)
            };
            let o = if asc { o } else { o.reverse() };
            o.then(a.name.cmp(&b.name)).then(a.key.pid.cmp(&b.key.pid))
        };
        let mut rows = Vec::with_capacity(procs.len());
        let mut groupes: HashMap<Key, Vec<Key>> = HashMap::new();
        if self.s.par_appli {
            let mut par: HashMap<&str, Vec<usize>> = HashMap::new();
            for (i, p) in procs.iter().enumerate().filter(|(_, p)| visible(p) && matches(p)) {
                par.entry(&*p.name).or_default().push(i);
            }
            // (clé de la ligne, processus principal, total, processus)
            let mut v: Vec<(Key, usize, Agg, Vec<usize>)> = par
                .into_iter()
                .map(|(nom, mut l)| {
                    l.sort_by(|&a, &b| cmp(&procs[a], &procs[b], None, None));
                    let a = l.iter().fold(Agg::default(), |a, &i| {
                        let p = &procs[i];
                        Agg { cpu: a.cpu + p.cpu, mem: a.mem + p.mem, disk: a.disk + p.disk, gpu: a.gpu + p.gpu, gpu_mem: a.gpu_mem + p.gpu_mem, count: a.count + 1 }
                    });
                    // celui qui a une fenêtre, sinon le plus gros
                    let chef = l.iter().copied().max_by_key(|&i| (procs[i].window.is_some(), procs[i].mem)).unwrap_or(l[0]);
                    (if l.len() > 1 { cle_groupe(nom) } else { procs[chef].key }, chef, a, l)
                })
                .collect();
            if freeze {
                v.sort_by_key(|g| (rank.get(&g.0).copied().unwrap_or(usize::MAX), procs[g.1].key.pid));
            } else {
                v.sort_by(|a, b| cmp(&procs[a.1], &procs[b.1], Some(&a.2), Some(&b.2)));
            }
            for (k, chef, a, l) in v {
                if l.len() == 1 {
                    rows.push(Row { idx: chef, depth: 0, has_kids: false, open: false, agg: None, groupe: None });
                    continue;
                }
                let open = self.groupes_ouverts.contains(&k);
                rows.push(Row { idx: chef, depth: 0, has_kids: true, open, agg: Some(a), groupe: Some(k) });
                if open {
                    rows.extend(l.iter().map(|&i| Row { idx: i, depth: 1, has_kids: false, open: false, agg: None, groupe: None }));
                }
                // la fenêtre d'abord : « Basculer » vise le premier
                let mut cles: Vec<Key> = l.iter().map(|&i| procs[i].key).collect();
                cles.sort_by_key(|x| *x != procs[chef].key);
                groupes.insert(k, cles);
            }
        } else if !self.s.tree {
            let mut idx: Vec<usize> = (0..procs.len()).filter(|&i| visible(&procs[i]) && matches(&procs[i])).collect();
            idx.sort_by(|&a, &b| cmp(&procs[a], &procs[b], None, None));
            rows.extend(idx.into_iter().map(|i| Row { idx: i, depth: 0, has_kids: false, open: false, agg: None, groupe: None }));
        } else {
            let mut kids: HashMap<Key, Vec<usize>> = HashMap::new();
            let mut roots = Vec::new();
            for (i, p) in procs.iter().enumerate() {
                if !visible(p) {
                    continue;
                }
                match p.parent.filter(|k| self.by_key.get(k).map(|&j| visible(&procs[j])).unwrap_or(false)) {
                    Some(par) => kids.entry(par).or_default().push(i),
                    None => roots.push(i),
                }
            }
            // agrégats + filtre (un nœud est gardé si lui ou un descendant correspond)
            let mut agg: HashMap<Key, Agg> = HashMap::new();
            let mut keep: HashSet<Key> = HashSet::new();
            fn walk(i: usize, procs: &[Proc], kids: &HashMap<Key, Vec<usize>>, agg: &mut HashMap<Key, Agg>, keep: &mut HashSet<Key>, m: &dyn Fn(&Proc) -> bool, depth: u32) -> (Agg, bool) {
                let p = &procs[i];
                let mut a = Agg { cpu: p.cpu, mem: p.mem, disk: p.disk, gpu: p.gpu, gpu_mem: p.gpu_mem, count: 1 };
                let mut any = m(p);
                if depth < 64 {
                    if let Some(ch) = kids.get(&p.key) {
                        for &c in ch {
                            let (ca, ck) = walk(c, procs, kids, agg, keep, m, depth + 1);
                            a.cpu += ca.cpu;
                            a.mem += ca.mem;
                            a.disk += ca.disk;
                            a.gpu += ca.gpu;
                            a.gpu_mem += ca.gpu_mem;
                            a.count += ca.count;
                            any |= ck;
                        }
                    }
                }
                agg.insert(p.key, a);
                if any {
                    keep.insert(p.key);
                }
                (a, any)
            }
            for &r in &roots {
                walk(r, procs, &kids, &mut agg, &mut keep, &matches, 0);
            }
            let filtering = !q.is_empty();
            let sort_list = |v: &mut Vec<usize>| v.sort_by(|&a, &b| cmp(&procs[a], &procs[b], agg.get(&procs[a].key), agg.get(&procs[b].key)));
            sort_list(&mut roots);
            let mut stack: Vec<(usize, u16)> = roots.iter().rev().filter(|&&i| keep.contains(&procs[i].key)).map(|&i| (i, 0)).collect();
            while let Some((i, d)) = stack.pop() {
                let p = &procs[i];
                let mut ch: Vec<usize> = kids.get(&p.key).cloned().unwrap_or_default();
                ch.retain(|&c| keep.contains(&procs[c].key));
                let has_kids = !ch.is_empty();
                let open = has_kids && (filtering || !self.collapsed.contains(&p.key));
                rows.push(Row { idx: i, depth: d, has_kids, open, agg: (has_kids && !open).then(|| agg[&p.key]), groupe: None });
                if open && d < 60 {
                    sort_list(&mut ch);
                    for &c in ch.iter().rev() {
                        stack.push((c, d + 1));
                    }
                }
            }
        }
        if !self.freeze {
            self.rank = rows.iter().enumerate().map(|(n, r)| (r.cle(procs), n)).collect();
        }
        self.rows = rows;
        self.groupes = groupes;
        let groupes = &self.groupes;
        self.selected.retain(|k| k.pid != PID_GROUPE || groupes.contains_key(k));
        self.cursor = self.cursor.filter(|k| k.pid != PID_GROUPE || groupes.contains_key(k));
    }

    /// Rien n'est déplié dans la liste affichée (arbre ou groupes).
    pub fn tout_replie(&self) -> bool {
        self.rows.iter().all(|r| !r.open)
    }

    /// Replie ou déplie toute la liste ; le curseur remonte sur la ligne qui le contient encore.
    pub fn replier_tout(&mut self, replier: bool) {
        let Some(snap) = self.snap.clone() else { return };
        if self.s.par_appli {
            self.groupes_ouverts = if replier { HashSet::new() } else { self.groupes.keys().copied().collect() };
        } else {
            self.collapsed = if replier { snap.procs.iter().filter_map(|p| p.parent).collect() } else { HashSet::new() };
        }
        self.rows_dirty = true;
        self.rebuild_rows();
        let visibles: HashSet<Key> = self.row_keys().into_iter().collect();
        if let Some(c) = self.cursor.filter(|c| !visibles.contains(c)) {
            let mut k = self.groupes.iter().find(|(_, v)| v.contains(&c)).map(|(g, _)| *g);
            let mut p = self.proc(c).and_then(|p| p.parent);
            while let (None, Some(q)) = (k, p) {
                k = Some(q).filter(|q| visibles.contains(q));
                p = self.proc(q).and_then(|p| p.parent);
            }
            self.cursor = k;
            self.selected = k.into_iter().collect();
        }
        self.scroll_to_cursor = true;
    }

    pub fn row_keys(&self) -> Vec<Key> {
        let Some(snap) = &self.snap else { return Vec::new() };
        self.rows.iter().map(|r| r.cle(&snap.procs)).collect()
    }

    /// Sélection effective pour les actions : la sélection, sinon la ligne sous le curseur.
    pub fn targets(&self) -> Vec<Key> {
        let v: Vec<Key> = if !self.selected.is_empty() {
            let mut v: Vec<Key> = self.selected.iter().copied().collect();
            v.sort();
            v
        } else {
            self.cursor.into_iter().collect()
        };
        self.deplier(&v)
    }

    /// Remplace chaque ligne de groupe par ses processus.
    pub fn deplier(&self, keys: &[Key]) -> Vec<Key> {
        let mut vus = HashSet::new();
        keys.iter().flat_map(|k| self.groupes.get(k).map_or(std::slice::from_ref(k), |v| v.as_slice())).copied().filter(|k| vus.insert(*k)).collect()
    }

    pub fn move_cursor(&mut self, delta: i32, extend: bool) {
        let keys = self.row_keys();
        if keys.is_empty() {
            return;
        }
        let cur = self.cursor.and_then(|c| keys.iter().position(|k| *k == c));
        let n = keys.len() as i32;
        let next = match cur {
            None => if delta >= 0 { 0 } else { n - 1 },
            Some(i) => (i as i32 + delta).clamp(0, n - 1),
        } as usize;
        let k = keys[next];
        self.cursor = Some(k);
        if extend {
            let a = self.anchor.and_then(|a| keys.iter().position(|x| *x == a)).unwrap_or(next);
            let (lo, hi) = (a.min(next), a.max(next));
            self.selected = keys[lo..=hi].iter().copied().collect();
        } else {
            self.anchor = Some(k);
            self.selected = [k].into_iter().collect();
        }
        self.scroll_to_cursor = true;
    }

    pub fn select_key(&mut self, k: Key) {
        // si la cible est dans un sous-arbre replié, on déplie ses ancêtres
        let mut cur = self.proc(k).and_then(|p| p.parent);
        while let Some(par) = cur {
            self.collapsed.remove(&par);
            cur = self.proc(par).and_then(|p| p.parent);
        }
        if let Some(n) = self.proc(k).map(|p| cle_groupe(&p.name)) {
            self.groupes_ouverts.insert(n);
        }
        self.filter.clear();
        self.s.view = View::Procs;
        self.cursor = Some(k);
        self.anchor = Some(k);
        self.selected = [k].into_iter().collect();
        self.scroll_to_cursor = true;
        self.rows_dirty = true;
    }

    // ---------- Actions ----------
    pub fn apply_actions(&mut self) {
        let acts = std::mem::take(&mut self.actions);
        for a in acts {
            self.apply(a);
        }
    }

    fn names(&self, keys: &[Key]) -> String {
        let mut v: Vec<String> = keys.iter().filter_map(|k| self.proc(*k)).map(|p| format!("{} ({})", p.name, p.key.pid)).collect();
        if v.len() > 4 {
            let n = v.len() - 4;
            v.truncate(4);
            v.push(tr!("et {n} autre(s)|et {n} autre(s)", n = n));
        }
        v.join(", ")
    }

    pub fn apply(&mut self, a: Action) {
        match a {
            Action::Kill(keys, tree) => {
                if keys.is_empty() {
                    return;
                }
                if self.s.confirm_kill {
                    let names = self.names(&keys);
                    self.confirm = Some(Confirm::Kill { keys, tree, names });
                } else {
                    self.apply(Action::KillNow(keys, tree));
                }
            }
            Action::KillNow(keys, tree) => {
                let names: Vec<String> = keys.iter().filter_map(|k| self.proc(*k)).map(|p| p.name.to_string()).collect();
                let nom = if names.len() == 1 { names[0].clone() } else { format!("{} processus", names.len()) };
                let (cibles, refus) = self.a_terminer(&keys, tree);
                let serveurs = self.serveurs_de(&keys, tree);
                self.selected.clear();
                self.spawn_job(crate::travail::Travail::Terminer { cibles, refus, nom, serveurs });
            }
            Action::Close(keys) => {
                let (mut n, mut err) = (0, None);
                for k in &keys {
                    match sys::close_gracefully(k.pid, k.ctime) {
                        Ok(oui) => {
                            n += oui as usize;
                            if let Some(p) = self.proc(*k).filter(|_| oui) {
                                let nom = p.name.to_string();
                                self.fermetures.push((*k, nom, std::time::Instant::now()));
                            }
                        }
                        Err(e) => err = Some(e),
                    }
                }
                match err {
                    Some(e) if n == 0 => self.toast(e, true),
                    None if n == 0 => self.toast(tr!("Aucune fenêtre à fermer (utilise « Terminer »)"), true),
                    _ => self.toast(tr!("Fermeture demandée à {n} processus|Fermeture demandée à {n} processus", n = n), false),
                }
                self.sample_now();
            }
            // reprendre est toujours permis
            Action::Suspend(keys, false) => self.apply(Action::SuspendNow(keys, false)),
            Action::Suspend(keys, true) => {
                let permis = self.suspendables(&keys);
                match (permis.len(), keys.len()) {
                    (0, 0) => {}
                    (0, _) => {
                        let nom = keys.iter().find_map(|k| self.proc(*k)).map(|p| p.name.to_string()).unwrap_or_default();
                        self.toast(tr!("{x} est protégé", x = nom), true);
                    }
                    (1, _) => self.apply(Action::SuspendNow(permis, true)),
                    _ => {
                        let names = self.names(&permis);
                        self.confirm = Some(Confirm::Suspend { keys: permis, names });
                    }
                }
            }
            Action::SuspendNow(keys, on) => self.spawn_job(crate::travail::Travail::Suspendre(keys, on)),
            Action::Priority(keys, p) => {
                let mut err = None;
                for k in &keys {
                    if let Err(e) = sys::set_priority(k.pid, k.ctime, p) {
                        err = Some(e);
                    }
                }
                match err {
                    Some(e) => self.toast(e, true),
                    None => self.toast(tr!("Priorité : {p}", p = p.label()), false),
                }
                self.sample_now();
            }
            Action::Focus(k) => {
                if !sys::focus_window_of(k.pid) {
                    self.toast(tr!("Ce processus n’a pas de fenêtre"), true);
                }
            }
            Action::OpenLocation(k) => match self.proc(k).and_then(|p| p.path.clone()) {
                Some(p) => sys::open_location(&p),
                None => self.toast(tr!("Emplacement inconnu (processus protégé ?)"), true),
            },
            Action::Copy(s) => {
                self.ctx.copy_text(s);
                self.toast(tr!("Copié"), false);
            }
            Action::Select(k) => self.select_key(k),
            Action::Clean(keys) => {
                if !keys.is_empty() {
                    self.confirm = Some(Confirm::Clean(keys));
                }
            }
            Action::CleanNow(keys) => {
                let ghosts: Vec<Ghost> = self.ghosts.iter().filter(|g| keys.contains(&g.key)).cloned().collect();
                let plan = self.plan_chasses(&ghosts);
                self.toast(tr!("Nettoyage en cours ({n} fantôme(s))…|Nettoyage en cours ({n} fantôme(s))…", n = plan.len()), false);
                self.spawn_job(crate::travail::Travail::Nettoyer(plan));
            }
            Action::IgnoreApp(nom) => {
                if !self.s.surv_ignore.iter().any(|n| n.eq_ignore_ascii_case(&nom)) {
                    self.s.surv_ignore.push(nom.clone());
                    self.s.save();
                }
                self.alertes.oublier_appli(&nom);
                self.toast(tr!("« {x} » ne sera plus signalé", x = nom), false);
            }
            Action::UnignoreApp(nom) => {
                self.s.surv_ignore.retain(|n| !n.eq_ignore_ascii_case(&nom));
                self.s.save();
            }
            Action::DismissAlert(i) => self.alertes.fermer(i),
            Action::Relancer(nom, r) => {
                if crate::demo::enabled() {
                    return;
                }
                self.toast(tr!("Relance de « {x} »…", x = nom), false);
                self.spawn_job(crate::travail::Travail::Relancer(nom, r));
            }
            Action::OuvrirPort(port) => {
                let _ = std::process::Command::new("explorer.exe").arg(format!("http://localhost:{port}")).spawn();
            }
            Action::Eco(keys, on) => match self.changer_eco(&keys, on) {
                (0, _, Some(e)) => self.toast(e, true),
                (0, _, None) => self.toast(tr!("Processus protégé"), true),
                (n, _, _) if on => self.toast(tr!("Mode efficacité : {n} processus|Mode efficacité : {n} processus", n = n), false),
                (n, _, _) => self.toast(tr!("Mode efficacité retiré : {n} processus|Mode efficacité retiré : {n} processus", n = n), false),
            },
            Action::EcoRegle(nom, on) => {
                self.s.eco_regles.retain(|r| !r.eq_ignore_ascii_case(&nom));
                if on {
                    self.s.eco_regles.push(nom.clone());
                }
                self.s.save();
                let keys: Vec<Key> = self.snap.as_ref().map(|s| s.procs.iter().filter(|p| p.name.eq_ignore_ascii_case(&nom)).map(|p| p.key).collect()).unwrap_or_default();
                self.changer_eco(&keys, on);
                self.toast(if on { tr!("« {x} » : toujours en efficacité", x = nom) } else { tr!("« {x} » : règle d’efficacité retirée", x = nom) }, false);
            }
            Action::Whitelist(rule) => {
                if !self.s.whitelist.contains(&rule) {
                    self.s.whitelist.push(rule.clone());
                    self.s.save();
                }
                self.toast(tr!("« {x} » ne sera plus proposé", x = rule), false);
                self.sample_now();
            }
            Action::Unwhitelist(rule) => {
                self.s.whitelist.retain(|r| r != &rule);
                self.s.save();
                self.sample_now();
            }
            Action::GameMode => {
                // confirmation seulement quand le mode jeu va terminer des processus
                if self.s.game_kill && !self.safe_ghosts().is_empty() {
                    self.s.view = View::Hunter;
                    self.confirm = Some(Confirm::Game);
                } else {
                    self.run_game_mode();
                }
            }
            Action::GameExit => self.exit_game_mode(),
            Action::Elevate => {
                self.s.save();
                if sys::run_elevated("--after-elevate", false) {
                    std::process::exit(0);
                } else {
                    self.toast(tr!("Élévation annulée"), true);
                }
            }
            // question de Windows (UAC) puis attente : hors du fil de la fenêtre
            Action::TaskmgrToggle => self.spawn_job(crate::travail::Travail::Gestionnaire(!self.taskmgr)),
            Action::TaskmgrUpdate => self.spawn_job(crate::travail::Travail::Gestionnaire(true)),
            Action::SampleNow => self.sample_now(),
            Action::SetView(v) => self.s.view = v,
            Action::Trim(keys) => {
                let cibles = keys.iter().filter_map(|k| self.proc(*k)).map(|p| crate::travail::Cible { key: p.key, name: p.name.to_string(), mem: p.mem }).collect();
                self.spawn_job(crate::travail::Travail::Veille(cibles));
            }
            Action::KillPort(port) => {
                let keys: Vec<Key> = self.snap.as_ref().map(|s| s.procs.iter().filter(|p| p.ports.iter().any(|x| x.tcp && x.port == port)).map(|p| p.key).collect()).unwrap_or_default();
                if keys.is_empty() {
                    self.toast(tr!("Rien n’écoute sur :{port}", port = port), true);
                } else {
                    self.apply(Action::Kill(keys, true));
                }
            }
            Action::SleepProject(dir) => {
                let Some(pr) = self.projet(&dir) else { return };
                self.spawn_job(crate::travail::Travail::Sieste(pr.name, pr.keys, true));
            }
            Action::WakeProject(dir) => {
                let Some(pr) = self.projet(&dir) else { return };
                self.spawn_job(crate::travail::Travail::Sieste(pr.name, pr.keys, false));
            }
            Action::ToutReveiller => self.spawn_job(crate::travail::Travail::Reveiller(self.a_reveiller.clone())),
            Action::Executer(l) => self.spawn_job(crate::travail::Travail::Executer(l)),
            Action::Explorateur => {
                if sys::bureau_present() {
                    self.confirm = Some(Confirm::Explorateur);
                } else {
                    self.spawn_job(crate::travail::Travail::Explorateur);
                }
            }
            Action::GestionnaireWindows => {
                if let Err(e) = sys::gestionnaire_windows() {
                    self.toast(e, true);
                }
            }
            Action::OublierJeu(cle) => {
                self.s.game_peaks.remove(&cle);
                self.s.save();
            }
            Action::StartupToggle(i, on) => {
                if let Some(e) = self.startup.as_ref().and_then(|v| v.get(i)).cloned() {
                    self.spawn_job(crate::travail::Travail::Demarrage(e, on));
                }
            }
            Action::StartupRefresh => self.spawn_job(crate::travail::Travail::ListeDemarrage),
            Action::WebSearch(name) => {
                let q: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '+' }).collect();
                let _ = std::process::Command::new("explorer.exe").arg(format!("https://www.google.com/search?q={q}+{}+windows", tr!("processus"))).spawn();
            }
        }
    }

    /// Endort un projet (processus suspendus, RAM libérée). Sert l'interface et `--pause-projet`.
    /// Renvoie (nom, processus suspendus, octets libérés, erreurs), ou `None` si le projet n'est pas en cours.
    pub fn endormir_projet(&mut self, dir: &str) -> Option<(String, usize, u64, Vec<String>)> {
        let pr = self.projet(dir)?;
        let (n, freed, errs, journal) = crate::travail::sieste(&pr.name, &pr.keys);
        self.log(journal);
        Some((pr.name, n, freed, errs))
    }

    fn projet(&self, dir: &str) -> Option<crate::qol::Project> {
        self.projects.iter().find(|p| crate::qol::meme_dossier(&p.dir, dir)).cloned()
    }

    /// Réveille un projet (reprise puis préchargement). Renvoie (nom, processus repris).
    pub fn reveiller_projet(&mut self, dir: &str) -> Option<(String, usize)> {
        let pr = self.projet(dir)?;
        Some((pr.name, crate::travail::reveil(&pr.keys)))
    }

    /// Serveurs de dev qui vont mourir avec ces processus, avec de quoi les relancer (nom, commande).
    fn serveurs_de(&self, keys: &[Key], tree: bool) -> Vec<(String, crate::relance::Relance)> {
        let Some(snap) = &self.snap else { return Vec::new() };
        let arbre = |k: Key| -> Vec<&Proc> { hunter::kill_order(&snap.procs, k).into_iter().filter_map(|k| self.proc(k)).collect() };
        let dev = |p: &Proc| hunter::is_dev_tool(&p.name.to_ascii_lowercase());
        let vises: HashSet<Key> = if tree { keys.iter().flat_map(|k| hunter::kill_order(&snap.procs, *k)).collect() } else { keys.iter().copied().collect() };
        vises
            .iter()
            .filter_map(|k| self.proc(*k))
            // le plus haut de la chaîne : « npm run dev », pas le vite qu'il a lancé
            .filter(|p| dev(p) && !p.parent.is_some_and(|q| vises.contains(&q) && self.proc(q).is_some_and(dev)))
            .filter_map(|p| Some((p.name.to_string(), crate::relance::retenir_arbre(p, arbre(p.key).into_iter())?)))
            .collect()
    }

    /// Processus à terminer, enfants d'abord, sans Lookout ; et les refus (processus vitaux).
    fn a_terminer(&self, keys: &[Key], tree: bool) -> (Vec<crate::travail::Cible>, Vec<String>) {
        let Some(snap) = &self.snap else { return Default::default() };
        let mut order: Vec<Key> = if tree { keys.iter().flat_map(|k| hunter::kill_order(&snap.procs, *k)).collect() } else { keys.to_vec() };
        let mut seen = HashSet::new();
        order.retain(|k| seen.insert(*k));
        let (mut cibles, mut refus) = (Vec::new(), Vec::new());
        for p in order.into_iter().filter_map(|k| self.proc(k)).filter(|p| p.key.pid != self.self_pid) {
            if p.key.pid <= 4 || vital(&p.name.to_ascii_lowercase()) {
                refus.push(tr!("{x} est vital pour Windows", x = p.name));
            } else {
                cibles.push(crate::travail::Cible { key: p.key, name: p.name.to_string(), mem: p.mem });
            }
        }
        (cibles, refus)
    }

    /// Cibles d'un arbre (enfants d'abord), sans les processus vitaux ni Vigie.
    fn cibles(&self, roots: &[Key]) -> Vec<crate::travail::Cible> {
        self.a_terminer(roots, true).0
    }

    /// Plan de chasse (exécuté sur un thread par `travail`).
    pub fn plan_chasses(&self, ghosts: &[Ghost]) -> Vec<crate::travail::Chasse> {
        use crate::travail::{Chasse, Remede};
        ghosts
            .iter()
            .map(|g| Chasse {
                relance: if g.fix == Fix::KillTree && !crate::demo::enabled() { self.serveurs_de(&[g.key], true).pop().map(|(_, r)| r) } else { None },
                name: g.name.clone(),
                ram: g.ram,
                remede: match &g.fix {
                    Fix::KillTree => Remede::Tuer(self.cibles(&[g.key])),
                    Fix::WslShutdown => Remede::WslShutdown,
                    Fix::DockerStop(id) => Remede::DockerStop(id.clone()),
                    Fix::DockerQuit => {
                        let roots: Vec<Key> = self
                            .snap
                            .as_ref()
                            .map(|s| s.procs.iter().filter(|p| hunter::is_docker_name(&p.name.to_ascii_lowercase())).map(|p| p.key).collect())
                            .unwrap_or_default();
                        Remede::DockerQuit(self.cibles(&roots))
                    }
                },
            })
            .collect()
    }

    pub fn spawn_job(&mut self, t: crate::travail::Travail) {
        self.busy += 1;
        let tx = self.job_tx.clone();
        let waker = self.waker.clone();
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("travail".into())
            .spawn(move || {
                let _ = tx.send(crate::travail::executer(t));
                match waker.get() {
                    Some(w) => w(),
                    None => ctx.request_repaint(),
                }
            })
            .ok();
    }

    fn job_done(&mut self, f: crate::travail::Fini) {
        self.busy = self.busy.saturating_sub(1);
        self.log(f.journal);
        if f.jeu {
            self.game_active = true;
            self.game_freed += f.libere;
        }
        if f.fin {
            self.game_active = false;
        }
        if let Some(l) = f.demarrage {
            if let Some(s) = &self.snap {
                self.startup_ram = crate::startup::ram_table(&l, &s.procs);
            }
            self.startup = Some(l);
        }
        if f.gestionnaire {
            self.taskmgr = sys::taskmgr_replaced();
            self.taskmgr_stale = sys::passerelle_a_poser();
        }
        // simple lecture : rien à dire, rien à remesurer
        if !f.message.is_empty() {
            self.toast(f.message, f.erreur);
            self.sample_now();
        }
    }

    /// Mode sans fenêtre : attend la fin des travaux lancés.
    pub fn wait_jobs(&mut self, timeout: Duration) {
        let t0 = std::time::Instant::now();
        while self.busy > 0 && t0.elapsed() < timeout {
            match self.job_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(f) => self.job_done(f),
                Err(_) => continue,
            }
        }
    }

    pub fn log(&mut self, recs: Vec<crate::journal::Rec>) {
        if recs.is_empty() {
            return;
        }
        crate::journal::append(&recs);
        self.journal.extend(recs);
    }

    /// Vide la RAM des processus sans les fermer.

    /// Processus qu'on a le droit de figer : mêmes refus que le chasseur (Windows, l'Explorateur, les
    /// agents IA, Lookout et ceux qui l'ont lancé…).
    pub fn suspendables(&self, keys: &[Key]) -> Vec<Key> {
        let Some(snap) = &self.snap else { return Vec::new() };
        let intouchables = crate::qol::self_and_ancestors(snap, self.self_pid);
        keys.iter().filter_map(|k| self.proc(*k)).filter(|p| !crate::alertes::protege(p, &intouchables) && !vital(&p.name.to_ascii_lowercase())).map(|p| p.key).collect()
    }

    /// Processus à laisser tranquilles avant de jouer : les jeux et les agents IA, avec tout ce qu'ils
    /// ont lancé, Lookout et ceux qui l'ont lancé.
    fn a_laisser(&self, snap: &Snapshot) -> HashSet<Key> {
        let mut out = crate::qol::self_and_ancestors(snap, self.self_pid);
        for p in &snap.procs {
            let jeu = p.path.as_deref().is_some_and(crate::qol::is_game_path);
            let ia = p.cmd.as_deref().is_some_and(hunter::is_ai_cmd);
            if (jeu || ia) && !out.contains(&p.key) {
                out.extend(hunter::kill_order(&snap.procs, p.key));
            }
        }
        out
    }

    /// Apps en arrière-plan à mettre en veille avant de jouer : processus de l'utilisateur > 64 Mo,
    /// hors Windows, hors protégés (Discord, Steam…), hors jeux et agents IA, hors fenêtre au premier
    /// plan et hors Vigie.
    pub fn trim_candidates(&self) -> Vec<Key> {
        let Some(snap) = &self.snap else { return Vec::new() };
        let fg = sys::foreground_pid();
        let laisser = self.a_laisser(snap);
        snap.procs
            .iter()
            .filter(|p| p.session == self.session && p.key.pid > 4 && p.key.pid != fg && !laisser.contains(&p.key))
            .filter(|p| p.ws > 64 << 20)
            .filter(|p| {
                let n = p.name.to_ascii_lowercase();
                !hunter::is_protected_name(&n) && !vital(&n) && !self.s.whitelist.iter().any(|r| hunter::matches_rule(r, &p.name, p.cmd.as_deref()))
            })
            .map(|p| p.key)
            .collect()
    }

    // ---------- Mode avant de jouer ----------
    /// Case d'un fantôme : le choix de l'utilisateur, sinon « sûr » du moment.
    pub fn coche(&self, g: &Ghost) -> bool {
        self.checked.get(&g.key).copied().unwrap_or(g.safe)
    }

    /// Fantômes sûrs, sauf ceux que l'utilisateur a décochés.
    pub fn safe_ghosts(&self) -> Vec<Ghost> {
        self.ghosts.iter().filter(|g| g.safe && self.coche(g)).cloned().collect()
    }

    /// Projets dont au moins un processus est suspendu.
    pub fn projets_endormis(&self) -> Vec<crate::qol::Project> {
        self.projects.iter().filter(|p| p.asleep()).cloned().collect()
    }

    /// Mode avant de jouer : le plan est préparé ici, exécuté sur un thread (aucun gel).
    pub fn run_game_mode(&mut self) {
        let plan = crate::travail::PlanJeu {
            chasses: if self.s.game_kill { self.plan_chasses(&self.safe_ghosts()) } else { Vec::new() },
            veille: if self.s.game_trim {
                self.trim_candidates().into_iter().filter_map(|k| self.proc(k)).map(|p| crate::travail::Cible { key: p.key, name: p.name.to_string(), mem: p.mem }).collect()
            } else {
                Vec::new()
            },
            purge: self.s.game_purge && self.elevated,
            power: self.s.game_power,
        };
        self.game_active = true;
        self.toast(tr!("Mode jeu en cours…"), false);
        self.spawn_job(crate::travail::Travail::Jeu(plan));
    }

    pub fn exit_game_mode(&mut self) {
        self.spawn_job(crate::travail::Travail::Finir);
    }
}

/// Les tuer provoque un écran bleu ou une déconnexion.
pub const CRITICAL: &[&str] = &["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "memory compression", "secure system", "lsaiso.exe"];

/// Jamais terminés, même en admin : `CRITICAL`, l'affichage et les hôtes de services (la session ou
/// Windows peut tomber avec). `sys::kill` demande en plus à Windows lui-même.
pub fn vital(lower: &str) -> bool {
    CRITICAL.contains(&lower) || ["svchost.exe", "dwm.exe", "fontdrvhost.exe"].contains(&lower)
}

pub fn human_bytes(b: u64) -> String {
    let fr = socle::i18n::current() == "fr";
    let b = b as f64;
    let (v, u) = if b >= 1024.0 * 1024.0 * 1024.0 {
        (b / (1024.0 * 1024.0 * 1024.0), if fr { "Go" } else { "GB" })
    } else if b >= 1024.0 * 1024.0 {
        (b / (1024.0 * 1024.0), if fr { "Mo" } else { "MB" })
    } else if b >= 1024.0 {
        (b / 1024.0, if fr { "Ko" } else { "KB" })
    } else {
        return format!("{} {}", b as u64, if fr { "o" } else { "B" });
    };
    let s = if v >= 100.0 { format!("{v:.0}") } else if v >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    format!("{} {u}", if fr { s.replace('.', ",") } else { s })
}

pub fn human_rate(b: f64) -> String {
    if b < 1024.0 * 0.1 {
        return tr!("0 Mo/s").into();
    }
    format!("{}/s", human_bytes(b as u64))
}

pub fn pct(v: f32) -> String {
    if v < 0.05 {
        pct_int(0.0)
    } else if v >= 10.0 {
        pct_int(v)
    } else if socle::i18n::current() == "fr" {
        format!("{v:.1} %").replace('.', ",")
    } else {
        format!("{v:.1}%")
    }
}

/// Pourcentage sans décimale : « 23 % » en français, « 23% » en anglais.
pub fn pct_int(v: f32) -> String {
    format!("{v:.0}{}", if socle::i18n::current() == "fr" { " %" } else { "%" })
}

#[cfg(test)]
mod reglages_tests {
    use super::{Col, Settings, View};

    /// Réglages d'une version plus récente : vue et colonne inconnues, champ en plus. Seuls ceux-là
    /// sautent, et rien ne disparaît du fichier.
    #[test]
    fn valeur_inconnue_ne_perd_rien_d_autre() {
        let d = std::env::temp_dir().join(format!("lookout-reglages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("settings.json");
        let mut s = Settings { whitelist: vec!["a.exe".into(), "b.exe".into()], eco_regles: vec!["c.exe".into()], par_appli: true, ..Default::default() };
        s.game_peaks.insert("jeu.exe".into(), crate::qol::GamePeak { name: "Jeu".into(), peak: 5, ..Default::default() });
        let mut v = serde_json::to_value(&s).unwrap();
        v["view"] = "Galaxie".into();
        v["cols"] = serde_json::json!(["Cpu", "Magie", "Mem"]);
        v["alerte_ram"] = "beaucoup".into();
        v["invente_en_2030"] = serde_json::json!({"x": 1});
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        let (l, dit): (Settings, _) = socle::settings::lire_de(&p);
        assert_eq!((l.view, l.cols.clone(), l.alerte_ram), (View::Procs, vec![Col::Cpu, Col::Mem], 90));
        assert_eq!((l.whitelist.len(), l.eco_regles.len(), l.par_appli, l.game_peaks["jeu.exe"].peak), (2, 1, true, 5));
        assert!(dit.message().is_some());
        socle::settings::save_to(&p, &l).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["invente_en_2030"]["x"], 1);
        // coupé en plein milieu : gardé à côté
        std::fs::write(&p, br#"{"whitelist": ["#).unwrap();
        assert!(matches!(socle::settings::lire_de::<Settings>(&p).1, socle::settings::Lecture::Abime(c) if c.is_file()));
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::Totals;

    /// Règle de sûreté : « Nettoyer » et le mode jeu ne terminent rien sans confirmation.
    /// Fantôme factice (PID inexistant) : aucun vrai processus n'est touché.
    #[test]
    fn nettoyer_demande_confirmation() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let k = Key { pid: 4_000_000_001, ctime: 1 };
        app.ghosts = vec![Ghost { key: k, name: "factice.exe".into(), kind: hunter::Kind::DevServer, reason: String::new(), ram: 1 << 20, count: 1, safe: true, fix: Fix::KillTree, rule: "factice.exe".into(), cmd: None }];
        app.apply(Action::Clean(vec![k]));
        assert!(matches!(app.confirm, Some(Confirm::Clean(_))), "une confirmation est demandée");
        assert_eq!(app.busy, 0, "rien n'est lancé avant le « oui »");
        app.confirm = None;
        app.apply(Action::GameMode);
        assert!(matches!(app.confirm, Some(Confirm::Game)));
        assert_eq!(app.busy, 0);
        app.apply(Action::Clean(Vec::new()));
        assert!(matches!(app.confirm, Some(Confirm::Game)), "liste vide : rien de plus");
    }

    fn instantane(procs: Vec<Proc>) -> Arc<Snapshot> {
        Arc::new(Snapshot { partiel: false, procs, totals: Totals::default(), cost_ms: 0.0, ncpu: 8, parts: String::new(), fullscreen: false })
    }

    /// Un serveur qui répond toutes les 5 s n'est pas « sûr », ni en fenêtre ni avec `--avant-jeu`.
    /// Vrai serveur jetable, mesuré par le vrai échantillonneur.
    #[test]
    fn serveur_utilise_jamais_sur() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        // lancé par un intermédiaire qui meurt aussitôt : orphelin, comme un terminal fermé
        let port = 48_100 + (std::process::id() % 400) as u16;
        let js = format!("require('http').createServer((q,r)=>r.end('ok')).listen({port},'127.0.0.1');setTimeout(()=>process.exit(),40000)");
        let lanceur = format!("const c=require('child_process').spawn(process.execPath,['-e',{js:?}],{{detached:true,stdio:'ignore',windowsHide:true}});c.unref();console.log(c.pid)");
        let o = crate::jetable("node").args(["-e", &lanceur]).output().unwrap();
        let pid: u32 = String::from_utf8_lossy(&o.stdout).trim().parse().expect("pid du serveur");
        let demander = || std::net::TcpStream::connect(("127.0.0.1", port)).and_then(|mut s| std::io::Write::write_all(&mut s, b"GET / HTTP/1.0\r\n\r\n").and_then(|_| std::io::Read::read_to_end(&mut s, &mut Vec::new()))).is_ok();
        let t0 = std::time::Instant::now();
        while !demander() && t0.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut vu = Vec::new();
        for headless in [false, true] {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx, Settings { gpu: false, interval_ms: 700, ..Default::default() });
            app.headless = headless;
            let t0 = std::time::Instant::now();
            while app.hist.cpu.0.len() < 4 && t0.elapsed() < Duration::from_secs(15) {
                assert!(demander());
                std::thread::sleep(Duration::from_millis(350));
                app.tick();
            }
            let g = app.ghosts.iter().find(|g| app.snap.as_ref().is_some_and(|s| hunter::kill_order(&s.procs, g.key).iter().any(|k| k.pid == pid)));
            vu.push(g.map(|g| (g.safe, g.reason.clone())));
        }
        let ct = sys::query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == pid).map(|r| r.create_time);
        if let Some(ct) = ct {
            let _ = sys::kill(pid, ct);
        }
        for v in vu {
            let (sur, raison) = v.expect("le serveur orphelin est proposé");
            assert!(!sur, "« {raison} » ne doit pas être sûr");
        }
    }

    /// Case décochée : protégée du mode jeu et de « Nettoyer les fantômes sûrs ». Sans choix, la case
    /// suit « sûr », même quand il change.
    #[test]
    fn decocher_protege() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let k = Key { pid: 4_000_000_001, ctime: 1 };
        let g = |safe| Ghost { key: k, name: "factice.exe".into(), kind: hunter::Kind::DevServer, reason: String::new(), ram: 1 << 20, count: 1, safe, fix: Fix::KillTree, rule: "factice.exe".into(), cmd: None };
        app.ghosts = vec![g(false)];
        assert!(!app.coche(&app.ghosts[0]) && app.safe_ghosts().is_empty());
        app.ghosts = vec![g(true)];
        assert!(app.coche(&app.ghosts[0]) && app.safe_ghosts().len() == 1);
        app.checked.insert(k, false);
        assert!(app.safe_ghosts().is_empty(), "décoché : épargné");
    }

    /// Suspendre : refusé pour un protégé, demandé au-delà d'un processus. Processus inventés.
    #[test]
    fn suspendre_est_garde() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let noms = ["outil.exe", "autre.exe", "lookout.exe", "explorer.exe", "dwm.exe"];
        let procs: Vec<Proc> = noms.iter().enumerate().map(|(i, n)| crate::demo::proc_vide(4_000_000_000 + 4 * i as u32, n)).collect();
        let k: Vec<Key> = procs.iter().map(|p| p.key).collect();
        app.on_snapshot(instantane(procs));
        assert_eq!(app.suspendables(&k), k[..2]);
        app.apply(Action::Suspend(k[2..].to_vec(), true));
        assert!(app.confirm.is_none() && app.last_toast().is_some_and(|t| t.contains("lookout.exe")));
        app.apply(Action::Suspend(k.clone(), true));
        assert!(matches!(&app.confirm, Some(Confirm::Suspend { keys, .. }) if keys[..] == k[..2]));
    }

    /// Terminer : jamais un processus vital, même trouvé par « Tout terminer ». Processus inventés.
    #[test]
    fn vitaux_jamais_vises() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let procs: Vec<Proc> = ["svchost.exe", "dwm.exe", "csrss.exe", "outil.exe"].iter().enumerate().map(|(i, n)| crate::demo::proc_vide(4_000_000_000 + 4 * i as u32, n)).collect();
        let k: Vec<Key> = procs.iter().map(|p| p.key).collect();
        app.on_snapshot(instantane(procs));
        assert_eq!(app.cibles(&k).iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["outil.exe"]);
        let (cibles, refus) = app.a_terminer(&k[..3], false);
        assert_eq!((cibles.len(), refus.len()), (0, 3));
    }

    /// Avant de jouer : ni le jeu, ni un agent IA, ni ce qu'ils ont lancé ne sont vidés de leur mémoire.
    #[test]
    fn veille_epargne_le_jeu_et_les_agents() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let p = |pid: u32, nom: &str, parent: Option<u32>, chemin: &str, cmd: &str| {
            let mut x = crate::demo::proc_vide(4_000_000_000 + pid, nom);
            x.parent = parent.map(|q| Key { pid: 4_000_000_000 + q, ctime: (4_000_000_000u32 + q) as i64 });
            x.ws = 6 << 30;
            x.path = Some(Arc::from(chemin));
            x.cmd = Some(Arc::from(cmd));
            x
        };
        app.on_snapshot(instantane(vec![
            p(4, "jeu.exe", None, r"D:\Games\Jeu\jeu.exe", ""),
            p(8, "aide.exe", Some(4), r"C:\x\aide.exe", ""),
            p(12, "node.exe", None, r"C:\n\node.exe", r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js"),
            p(16, "node.exe", Some(12), r"C:\n\node.exe", "node serveur-mcp.js"),
            p(20, "navigateur.exe", None, r"C:\n\navigateur.exe", ""),
        ]));
        assert_eq!(app.trim_candidates().iter().map(|k| k.pid - 4_000_000_000).collect::<Vec<_>>(), [20]);
    }

    /// Regroupement par programme : une ligne qui additionne, dépliable, et dont la sélection vise tous ses processus.
    #[test]
    fn regroupement_par_programme() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        app.s.par_appli = true;
        let p = |pid: u32, nom: &str, mo: u64, fen: bool| {
            let mut x = crate::demo::proc_vide(pid, nom);
            x.mem = mo << 20;
            x.window = fen.then(|| Arc::from("f"));
            x
        };
        let snap = |procs| Arc::new(Snapshot { partiel: false, procs, totals: Totals::default(), cost_ms: 0.0, ncpu: 8, parts: String::new(), fullscreen: false });
        let procs = vec![p(4, "nav.exe", 300, false), p(8, "nav.exe", 100, true), p(12, "seul.exe", 350, false), p(16, "nav.exe", 50, false)];
        app.on_snapshot(snap(procs.clone()));
        app.rebuild_rows();
        let g = cle_groupe("nav.exe");
        assert_eq!(app.row_keys(), vec![g, procs[2].key], "450 Mo avant 350");
        assert_eq!(app.rows[0].agg.map(|a| (a.mem >> 20, a.count)), Some((450, 3)));
        assert_eq!(app.rows[0].idx, 1, "le processus principal est celui qui a la fenêtre");
        app.selected = [g].into_iter().collect();
        app.cursor = Some(g);
        assert_eq!(app.targets().iter().map(|k| k.pid).collect::<Vec<_>>(), vec![8, 4, 16]);
        app.groupes_ouverts.insert(g);
        app.rebuild_rows();
        assert_eq!(app.rows.len(), 5);
        // plus qu'un processus : le groupe disparaît, la sélection aussi
        app.on_snapshot(snap(vec![procs[0].clone(), procs[2].clone()]));
        app.rebuild_rows();
        assert_eq!(app.row_keys(), vec![procs[2].key, procs[0].key]);
        assert!(app.selected.is_empty() && app.cursor.is_none());
    }

    /// « Tout replier » : il ne reste que les racines, le curseur suit, et tout revient.
    #[test]
    fn tout_replier() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let p = |pid: u32, parent: Option<u32>| {
            let mut x = crate::demo::proc_vide(pid, &format!("p{pid}.exe"));
            x.parent = parent.map(|q| Key { pid: q, ctime: q as i64 });
            x
        };
        let procs = vec![p(4, None), p(8, Some(4)), p(12, Some(8)), p(16, None)];
        app.on_snapshot(Arc::new(Snapshot { partiel: false, procs: procs.clone(), totals: Totals::default(), cost_ms: 0.0, ncpu: 8, parts: String::new(), fullscreen: false }));
        app.rebuild_rows();
        assert!(app.rows.len() == 4 && !app.tout_replie());
        app.cursor = Some(procs[2].key);
        app.selected = [procs[2].key].into_iter().collect();
        app.replier_tout(true);
        assert!(app.rows.len() == 2 && app.tout_replie());
        assert_eq!(app.cursor, Some(procs[0].key), "le curseur remonte sur la racine");
        app.replier_tout(false);
        assert_eq!(app.rows.len(), 4);
    }

    /// Mode efficacité : jamais sur un protégé, un agent IA, un autre utilisateur ou l'appelant.
    #[test]
    fn efficacite_permise() {
        let ctx = egui::Context::default();
        let app = App::new(&ctx, Settings::default());
        let mut x = crate::demo::proc_vide(100, "outil.exe");
        let vide = HashSet::new();
        assert!(app.eco_permis(&x, &vide));
        assert!(!app.eco_permis(&x, &[x.key].into_iter().collect()));
        x.cmd = Some(Arc::from(r"node C:\npm\node_modules\@openai\codex\bin\codex.js"));
        assert!(!app.eco_permis(&x, &vide));
        assert!(!app.eco_permis(&crate::demo::proc_vide(104, "claude.exe"), &vide));
        assert!(!app.eco_permis(&crate::demo::proc_vide(108, "explorer.exe"), &vide));
        let mut s = crate::demo::proc_vide(112, "outil.exe");
        s.session = 0;
        assert!(!app.eco_permis(&s, &vide));
    }

    /// Règle mémorisée sur un processus jetable : appliquée à son apparition, retirée avec la règle.
    #[test]
    fn regle_efficacite() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        // copie à un nom unique : la règle ne peut viser aucun vrai processus
        let exe = std::env::temp_dir().join(format!("lookout-eco-{}.exe", std::process::id()));
        std::fs::copy(std::path::Path::new(&std::env::var("WINDIR").unwrap()).join(r"System32\ping.exe"), &exe).unwrap();
        let mut c = crate::jetable(&exe).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        app.s.eco_regles = vec![exe.file_name().unwrap().to_string_lossy().to_uppercase()];
        let r = sys::query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == c.id()).unwrap();
        let mut p = crate::demo::proc_vide(r.pid, &r.name);
        p.key.ctime = r.create_time;
        let s = Snapshot { partiel: false, procs: vec![p.clone()], totals: Totals::default(), cost_ms: 0.0, ncpu: 8, parts: String::new(), fullscreen: false };
        app.appliquer_eco(&s, &HashSet::new());
        assert!(sys::eco_actif(c.id()) && app.eco.contains(&p.key));
        app.by_key = [(p.key, 0)].into_iter().collect();
        app.snap = Some(Arc::new(s));
        assert_eq!(app.changer_eco(&[p.key], false).0, 1);
        assert!(!sys::eco_actif(c.id()) && app.eco.is_empty());
        let _ = c.kill();
        let _ = c.wait();
        let _ = std::fs::remove_file(exe);
    }

    /// Objectif DIRECTION.md : recherche < 5 ms. 400 faux processus, frappe de « node », puis « :51 ».
    #[test]
    fn recherche_rapide() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, Settings::default());
        let procs: Vec<Proc> = (0..400u32)
            .map(|i| Proc {
                key: Key { pid: 1000 + i, ctime: i as i64 },
                ppid: if i % 7 == 0 { 0 } else { 1000 + i - 1 },
                parent: if i % 7 == 0 { None } else { Some(Key { pid: 999 + i, ctime: i as i64 - 1 }) },
                name: Arc::from(format!("{}.exe", ["node", "chrome", "code", "python", "svchost"][i as usize % 5]).as_str()),
                path: None,
                cmd: Some(Arc::from(format!(r"C:\Dev\projet{}\serveur.js --port {}", i % 9, 5000 + i).as_str())),
                session: 1,
                threads: 8,
                handles: 100,
                base_prio: 8,
                suspended: false,
                cpu: (i % 13) as f32,
                cpu_time: 0,
                mem: (i as u64) << 20,
                commit: 0,
                peak_ws: 0,
                ws: 0,
                disk: 0.0,
                gpu: 0.0,
                gpu_mem: 0, gpu_part: 0,
                window: None,
                ports: Arc::from(vec![crate::sys::Port { tcp: true, port: 5000 + i as u16, local_only: true, toutes: false }]),
                idle_secs: 0.0,
                age_secs: 0.0,
                idle_min: false,
                calme_secs: 0.0,
                io_ops: 0,
                clients: false,
                fige: false,
            })
            .collect();
        app.on_snapshot(Arc::new(Snapshot { partiel: false, procs, totals: Totals::default(), cost_ms: 0.0, ncpu: 8, parts: String::new(), fullscreen: false }));
        for q in ["n", "no", "nod", "node", ":51"] {
            app.filter = q.into();
            // le meilleur de cinq : un PC occupé ailleurs ne doit pas faire échouer le test
            let ms = (0..5)
                .map(|_| {
                    let t0 = std::time::Instant::now();
                    app.rebuild_rows();
                    t0.elapsed().as_secs_f64() * 1000.0
                })
                .fold(f64::MAX, f64::min);
            eprintln!("recherche « {q} » : {ms:.2} ms, {} lignes", app.rows.len());
            assert!(ms < 5.0, "« {q} » : {ms:.2} ms");
        }
    }
}
