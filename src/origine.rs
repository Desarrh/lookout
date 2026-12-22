//! « Pourquoi ça tourne ? » : chaîne des ancêtres, source (service, tâche planifiée, démarrage,
//! terminal, éditeur, agent IA, Docker), dossier de travail, projet, dépôt git et outil de dev.
//! Lecture seule, calculé à la demande (volet de détails, vue Ports, sortie JSON), jamais à la mesure.
use crate::hunter;
use crate::sampler::Key;
use crate::sys::{self, Raw};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Service,
    TachePlanifiee,
    Demarrage,
    Terminal,
    Editeur,
    AgentIa,
    Docker,
    /// lancé par une autre appli (ni terminal ni éditeur)
    Application,
    /// lancé à la main : bureau, menu Démarrer, barre des tâches
    Bureau,
    /// celui qui l'a lancé n'existe plus
    ParentDisparu,
    Windows,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Maillon {
    pub pid: u32,
    #[serde(skip)]
    pub ctime: i64,
    pub nom: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Projet {
    pub nom: String,
    pub dossier: String,
    /// racine du dépôt git et branche (ou début du commit si aucune branche)
    pub depot: Option<String>,
    pub branche: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Origine {
    pub source: Source,
    /// nom du service, de la tâche, du terminal…
    pub source_nom: Option<String>,
    /// du parent direct au plus ancien
    pub ancetres: Vec<Maillon>,
    pub orphelin: bool,
    pub dossier_travail: Option<String>,
    pub projet: Option<Projet>,
    pub outil: Option<String>,
}

const TERMINAUX: &[&str] = &["windowsterminal.exe", "wezterm-gui.exe", "alacritty.exe", "conemu64.exe", "conemu.exe", "mintty.exe", "hyper.exe", "tabby.exe", "warp.exe", "wt.exe"];
const SHELLS: &[&str] = &["cmd.exe", "powershell.exe", "pwsh.exe", "bash.exe", "sh.exe", "zsh.exe", "nu.exe", "wsl.exe"];
const EDITEURS: &[&str] = &["code.exe", "cursor.exe", "windsurf.exe", "zed.exe", "devenv.exe", "rider64.exe", "idea64.exe", "webstorm64.exe", "pycharm64.exe", "phpstorm64.exe", "sublime_text.exe", "notepad++.exe"];
const AGENTS: &[&str] = &["claude.exe", "codex.exe"];

/// Ce que le parcours des ancêtres doit savoir d'un processus (réel, ou inventé dans les tests).
struct Faits<'a> {
    services: &'a HashMap<u32, Vec<String>>,
    cmd: &'a dyn Fn(u32) -> Option<String>,
}

pub fn ancetres(raws: &[Raw], k: Key) -> Vec<Maillon> {
    let by: HashMap<u32, &Raw> = raws.iter().map(|r| (r.pid, r)).collect();
    let mut out: Vec<Maillon> = Vec::new();
    let Some(mut r) = by.get(&k.pid).copied().filter(|r| r.create_time == k.ctime) else { return out };
    while let Some(p) = by.get(&r.ppid).copied().filter(|p| r.ppid != 0 && p.pid != r.pid && p.create_time <= r.create_time) {
        if out.len() >= 32 {
            break;
        }
        out.push(Maillon { pid: p.pid, ctime: p.create_time, nom: p.name.clone() });
        r = p;
    }
    out
}

/// Source la plus parlante en remontant la chaîne. Renvoie aussi la position, dans la chaîne complète
/// (0 = le processus lui-même), de l'appli lancée par cette source.
fn remonter(chaine: &[Maillon], f: &Faits) -> (Source, Option<String>, usize) {
    let mut shell: Option<(usize, &str)> = None;
    for (i, m) in chaine.iter().enumerate() {
        let n = m.nom.to_ascii_lowercase();
        if m.pid <= 4 || ["wininit.exe", "smss.exe", "winlogon.exe", "csrss.exe"].contains(&n.as_str()) {
            return (Source::Windows, None, i);
        }
        if let Some(s) = f.services.get(&m.pid) {
            if i > 0 && s.iter().any(|s| s.eq_ignore_ascii_case("Schedule")) {
                return (Source::TachePlanifiee, None, i - 1);
            }
            return (Source::Service, Some(s.join(", ")), i);
        }
        if hunter::is_docker_name(&n) {
            return (Source::Docker, Some("Docker Desktop".into()), i);
        }
        if i == 0 {
            continue;
        }
        if AGENTS.contains(&n.as_str()) || (f.cmd)(m.pid).is_some_and(|c| hunter::is_ai_cmd(&c)) {
            return (Source::AgentIa, Some(m.nom.clone()), i - 1);
        }
        if EDITEURS.contains(&n.as_str()) {
            return (Source::Editeur, Some(m.nom.clone()), i - 1);
        }
        if TERMINAUX.contains(&n.as_str()) {
            return (Source::Terminal, Some(m.nom.clone()), i - 1);
        }
        if SHELLS.contains(&n.as_str()) {
            shell.get_or_insert((i - 1, &m.nom));
        }
        if n == "explorer.exe" {
            return match shell {
                Some((j, s)) => (Source::Terminal, Some(s.to_string()), j),
                None => (Source::Bureau, None, i - 1),
            };
        }
    }
    let haut = chaine.len().saturating_sub(1);
    match shell {
        Some((j, s)) => (Source::Terminal, Some(s.to_string()), j),
        None if haut == 0 => (Source::ParentDisparu, None, 0),
        None => (Source::Application, Some(chaine[haut].nom.clone()), haut),
    }
}

/// Entrée de démarrage qui lance `exe` (même exe, ou même appli rangée sous le dossier du lanceur).
fn entree_demarrage(exe: &str, liste: &[crate::startup::Entry]) -> Option<String> {
    let exe = exe.to_lowercase();
    let fichier = exe.rsplit('\\').next().unwrap_or("");
    liste
        .iter()
        .filter(|e| e.enabled)
        .find(|e| {
            e.exe.as_deref().is_some_and(|x| {
                let (dir, f) = x.rsplit_once('\\').unwrap_or(("", x));
                x == exe || (dir.matches('\\').count() >= 3 && exe.starts_with(&format!("{dir}\\")) && (f == fichier || f == "update.exe"))
            })
        })
        .map(|e| e.name.clone())
}

/// Nom de la tâche planifiée qui lance `exe` avec ces arguments (`schtasks /query /xml`, sans admin,
/// ~0,2 s). Mêmes arguments exigés : des dizaines de tâches lancent `rundll32.exe`. Deux tâches
/// identiques, ou aucune : pas de nom plutôt qu'un mauvais.
fn tache_de(xml: &str, exe: &str, args: &str) -> Option<String> {
    let texte = |l: &str, balise: &str| {
        let t = l.strip_prefix(&format!("<{balise}>"))?.strip_suffix(&format!("</{balise}>"))?;
        Some(crate::startup::expand(&t.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&apos;", "'").replace("&amp;", "&")))
    };
    let net = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let (mut nom, mut trouvees) = (String::new(), Vec::<String>::new());
    // (commande, arguments) de l'action en cours de lecture
    let mut action: Option<(String, String)> = None;
    for l in xml.lines().map(str::trim) {
        if let Some(n) = l.strip_prefix("<!-- ").and_then(|l| l.strip_suffix(" -->")) {
            nom = n.trim_start_matches('\\').to_string();
        } else if let Some(c) = texte(l, "Command") {
            action = Some((c.trim().trim_matches('"').to_string(), String::new()));
        } else if let (Some(a), Some(x)) = (action.as_mut(), texte(l, "Arguments")) {
            a.1 = x;
        } else if l == "</Exec>"
            && let Some((c, a)) = action.take()
            && c.eq_ignore_ascii_case(exe)
            && net(&a) == net(args)
            && !trouvees.contains(&nom)
        {
            trouvees.push(nom.clone());
        }
    }
    (trouvees.len() == 1).then(|| trouvees.remove(0))
}

/// Tout ce qu'on peut dire d'un processus, d'après une lecture de tous les processus et des services.
/// `None` s'il a disparu.
pub fn calculer_dans(raws: &[Raw], services: &HashMap<u32, Vec<String>>, k: Key) -> Option<Origine> {
    let moi = raws.iter().find(|r| r.pid == k.pid && r.create_time == k.ctime)?;
    let anc = ancetres(raws, k);
    let mut chaine = vec![Maillon { pid: moi.pid, ctime: moi.create_time, nom: moi.name.clone() }];
    chaine.extend(anc.iter().cloned());
    let (mut source, mut source_nom, i) = remonter(&chaine, &Faits { services, cmd: &sys::process_cmdline });
    let lancee = &chaine[i.min(chaine.len() - 1)];
    match source {
        Source::TachePlanifiee => {
            let cmd = sys::process_cmdline(lancee.pid).unwrap_or_default();
            source_nom = sys::process_path(lancee.pid).and_then(|exe| sys::run_hidden("schtasks.exe", &["/query", "/xml", "ONE"]).ok().and_then(|x| tache_de(&x, &exe, crate::relance::arguments(&cmd))));
        }
        Source::Bureau | Source::ParentDisparu => {
            // lancée dans les 10 min qui suivent l'ouverture de session : sans doute le démarrage de Windows
            let session = raws.iter().filter(|r| r.session == moi.session && r.name.eq_ignore_ascii_case("explorer.exe")).map(|r| r.create_time).min();
            let tot = session.is_some_and(|s| (-60..600).contains(&((lancee.ctime - s) / 10_000_000)));
            if let Some(n) = tot.then(|| sys::process_path(lancee.pid)).flatten().and_then(|p| entree_demarrage(&p, &crate::startup::list())) {
                source = Source::Demarrage;
                source_nom = Some(n);
            }
        }
        _ => {}
    }
    let exe = sys::process_path(k.pid);
    let cmd = sys::process_cmdline(k.pid);
    let dossier_travail = dossier_travail(k.pid, exe.as_deref());
    let projet = projet_de(dossier_travail.as_deref(), cmd.as_deref(), exe.as_deref());
    let outil = outil(&moi.name, cmd.as_deref(), projet.as_ref().map(|p| Path::new(&p.dossier)));
    Some(Origine { orphelin: anc.is_empty() && source == Source::ParentDisparu, source, source_nom, ancetres: anc, dossier_travail, projet, outil })
}

/// Dossier de travail. Jamais lu dans un jeu : les anti-triche n'aiment pas qu'on ouvre leur mémoire.
pub fn dossier_travail(pid: u32, exe: Option<&str>) -> Option<String> {
    if exe.is_none_or(crate::qol::is_game_path) {
        return None;
    }
    sys::process_cwd(pid).map(|d| if d.len() > 3 { d.trim_end_matches('\\').to_string() } else { d })
}

// ---------- Projet et dépôt git ----------
const MANIFESTES: &[&str] = &["package.json", "Cargo.toml", "pyproject.toml", "requirements.txt", "manage.py", "go.mod", "composer.json", "Gemfile", "pom.xml", "build.gradle", "deno.json"];

/// Projet d'après le dossier de travail, sinon un chemin de la ligne de commande, sinon l'exe.
pub fn projet_de(cwd: Option<&str>, cmd: Option<&str>, exe: Option<&str>) -> Option<Projet> {
    let mut bases: Vec<PathBuf> = cwd.map(PathBuf::from).into_iter().collect();
    for a in cmd.map(hunter::split_args).unwrap_or_default().into_iter().skip(1) {
        let p = PathBuf::from(a.trim_matches('"'));
        if p.is_absolute() {
            bases.push(p);
        }
    }
    bases.extend(exe.map(PathBuf::from));
    bases.iter().find_map(|b| projet_depuis(b))
}

fn projet_depuis(base: &Path) -> Option<Projet> {
    let texte = base.to_string_lossy();
    // réseau : pourrait bloquer plusieurs secondes
    if texte.starts_with(r"\\") {
        return None;
    }
    // `C:\x\node_modules\vite\bin\vite.js` appartient au projet `C:\x`
    let base = match texte.to_ascii_lowercase().find("\\node_modules\\") {
        Some(i) => PathBuf::from(&texte[..i]),
        None => base.to_path_buf(),
    };
    let maison = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let (mut dossier, mut depot) = (None, None);
    for d in base.ancestors().take(16) {
        // ni la racine d'un disque ni le dossier personnel ne sont un projet
        if d.parent().is_none() || maison.as_deref().is_some_and(|m| m == d) {
            break;
        }
        if dossier.is_none() && MANIFESTES.iter().any(|m| d.join(m).is_file()) {
            dossier = Some(d.to_path_buf());
        }
        if d.join(".git").exists() {
            depot = Some(d.to_path_buf());
            break;
        }
    }
    let dossier = dossier.or_else(|| depot.clone())?;
    Some(Projet {
        nom: dossier.file_name()?.to_string_lossy().into_owned(),
        dossier: dossier.to_string_lossy().into_owned(),
        branche: depot.as_deref().and_then(branche),
        depot: depot.map(|d| d.to_string_lossy().into_owned()),
    })
}

/// Branche lue dans `.git\HEAD` (git n'est pas lancé). `.git` peut être un fichier : dépôt secondaire.
fn branche(depot: &Path) -> Option<String> {
    let git = depot.join(".git");
    let git = if git.is_file() {
        let t = std::fs::read_to_string(&git).ok()?;
        depot.join(t.trim().strip_prefix("gitdir:")?.trim())
    } else {
        git
    };
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(b) => b.to_string(),
        None => head.chars().take(7).collect(),
    })
}

// ---------- Outil de dev ----------
/// Morceau de ligne de commande (minuscules, `/`) → outil. Le plus précis d'abord.
const OUTILS_CMD: &[(&str, &str)] = &[
    ("/next/dist/", "Next.js"),
    ("next dev", "Next.js"),
    ("next start", "Next.js"),
    ("/nuxt", "Nuxt"),
    ("/astro/", "Astro"),
    ("@remix-run/", "Remix"),
    ("@angular/cli", "Angular"),
    ("react-scripts", "Create React App"),
    ("storybook", "Storybook"),
    ("/gatsby/", "Gatsby"),
    ("webpack-dev-server", "Webpack"),
    ("webpack serve", "Webpack"),
    ("/parcel/", "Parcel"),
    ("@nestjs/cli", "NestJS"),
    ("/expo/", "Expo"),
    ("/vite/", "Vite"),
    ("vite.js", "Vite"),
    ("manage.py", "Django"),
    ("uvicorn", "Uvicorn"),
    ("gunicorn", "Gunicorn"),
    ("flask", "Flask"),
    ("streamlit", "Streamlit"),
    ("jupyter", "Jupyter"),
    ("http.server", "Python http.server"),
    ("artisan serve", "Laravel"),
    ("rails server", "Rails"),
    ("bin/rails", "Rails"),
    ("spring-boot", "Spring Boot"),
];
/// Dépendance de `package.json` → outil, quand la ligne de commande ne dit rien.
const OUTILS_PAQUET: &[(&str, &str)] = &[
    ("next", "Next.js"),
    ("nuxt", "Nuxt"),
    ("astro", "Astro"),
    ("@remix-run/dev", "Remix"),
    ("@sveltejs/kit", "SvelteKit"),
    ("@angular/core", "Angular"),
    ("gatsby", "Gatsby"),
    ("@nestjs/core", "NestJS"),
    ("vite", "Vite"),
    ("react-scripts", "Create React App"),
    ("express", "Express"),
    ("fastify", "Fastify"),
    ("koa", "Koa"),
    ("hono", "Hono"),
];
const OUTILS_EXE: &[(&str, &str)] = &[
    ("node", "Node.js"),
    ("bun", "Bun"),
    ("deno", "Deno"),
    ("python", "Python"),
    ("python3", "Python"),
    ("pythonw", "Python"),
    ("php", "PHP"),
    ("ruby", "Ruby"),
    ("java", "Java"),
    ("dotnet", ".NET"),
    ("go", "Go"),
    ("cargo", "Cargo"),
    ("hugo", "Hugo"),
    ("trunk", "Trunk"),
    ("caddy", "Caddy"),
    ("nginx", "nginx"),
    ("httpd", "Apache"),
    ("postgres", "PostgreSQL"),
    ("mysqld", "MySQL"),
    ("mariadbd", "MariaDB"),
    ("redis-server", "Redis"),
    ("mongod", "MongoDB"),
    ("ollama", "Ollama"),
    ("esbuild", "esbuild"),
];
/// Exe qui font tourner le programme de quelqu'un d'autre : la ligne de commande en dit plus.
const INTERPRETES: &[&str] = &["node", "bun", "deno", "python", "python3", "pythonw", "php", "ruby", "java"];

/// Outil de dev derrière un processus, ou `None` si ce n'en est pas un.
pub fn outil(nom: &str, cmd: Option<&str>, projet: Option<&Path>) -> Option<String> {
    let n = nom.to_ascii_lowercase();
    let n = n.trim_end_matches(".exe");
    let base = OUTILS_EXE.iter().find(|(e, _)| *e == n).map(|(_, o)| *o)?;
    if !INTERPRETES.contains(&n) {
        return Some(base.into());
    }
    // les arguments seulement : le chemin de l'exe peut contenir n'importe quel mot
    let args = cmd.map(|c| hunter::split_args(c).into_iter().skip(1).collect::<Vec<_>>().join(" ").to_ascii_lowercase().replace('\\', "/")).unwrap_or_default();
    let trouve = OUTILS_CMD.iter().find(|(m, _)| args.contains(m)).map(|(_, o)| *o);
    // SvelteKit et d'autres passent par Vite : le paquet est plus précis
    if let Some(o) = trouve.filter(|o| *o != "Vite") {
        return Some(o.into());
    }
    if ["node", "bun", "deno"].contains(&n)
        && let Some(o) = projet.and_then(paquet)
    {
        return Some(o.into());
    }
    Some(trouve.unwrap_or(base).into())
}

fn paquet(dossier: &Path) -> Option<&'static str> {
    let f = dossier.join("package.json");
    if std::fs::metadata(&f).ok()?.len() > 1 << 20 {
        return None;
    }
    let j: serde_json::Value = serde_json::from_slice(&std::fs::read(f).ok()?).ok()?;
    OUTILS_PAQUET.iter().find(|(d, _)| ["dependencies", "devDependencies"].iter().any(|s| j[s].get(d).is_some())).map(|(_, o)| *o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pid: u32, nom: &str) -> Maillon {
        Maillon { pid, ctime: pid as i64, nom: nom.into() }
    }

    fn source(ch: &[Maillon], services: &[(u32, &str)]) -> (Source, Option<String>, usize) {
        let s: HashMap<u32, Vec<String>> = services.iter().map(|(p, n)| (*p, vec![n.to_string()])).collect();
        remonter(ch, &Faits { services: &s, cmd: &|pid| (pid == 77).then(|| r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js".to_string()) })
    }

    #[test]
    fn sources() {
        let (node, cmd, exp) = (m(50, "node.exe"), m(40, "cmd.exe"), m(9, "explorer.exe"));
        assert_eq!(source(&[node.clone(), cmd.clone(), m(30, "WindowsTerminal.exe"), exp.clone()], &[]), (Source::Terminal, Some("WindowsTerminal.exe".into()), 1));
        assert_eq!(source(&[node.clone(), cmd.clone(), exp.clone()], &[]), (Source::Terminal, Some("cmd.exe".into()), 0));
        assert_eq!(source(&[node.clone(), cmd.clone(), m(30, "Code.exe"), exp.clone()], &[]).0, Source::Editeur);
        assert_eq!(source(&[node.clone(), cmd, m(77, "node.exe"), exp.clone()], &[]).0, Source::AgentIa);
        assert_eq!(source(&[node.clone(), exp.clone()], &[]), (Source::Bureau, None, 0));
        assert_eq!(source(&[m(60, "app.exe"), m(20, "svchost.exe"), m(5, "services.exe")], &[(20, "Schedule")]), (Source::TachePlanifiee, None, 0));
        assert_eq!(source(&[m(20, "svchost.exe")], &[(20, "Schedule")]), (Source::Service, Some("Schedule".into()), 0));
        assert_eq!(source(&[node.clone(), m(21, "pg.exe")], &[(21, "postgresql")]), (Source::Service, Some("postgresql".into()), 1));
        assert_eq!(source(std::slice::from_ref(&node), &[]).0, Source::ParentDisparu);
        assert_eq!(source(&[node, m(33, "com.docker.backend.exe")], &[]).0, Source::Docker);
        // un agent IA ouvert depuis un terminal : sa source est le terminal, pas lui-même
        assert_eq!(source(&[m(77, "node.exe"), m(30, "WindowsTerminal.exe"), exp], &[]).0, Source::Terminal);
    }

    #[test]
    fn taches_et_demarrage() {
        let t = |nom: &str, cmd: &str, args: &str| format!("<!-- \\{nom} -->\r\n\r\n<Exec>\r\n  <Command>{cmd}</Command>\r\n{}</Exec>\r\n", if args.is_empty() { String::new() } else { format!("  <Arguments>{args}</Arguments>\r\n") });
        let x = [t(r"Dossier\Une tâche", r"C:\a\x.exe", ""), t("Autre", "\"C:\\b c\\y.exe\"", ""), t("Un", r"C:\r.exe", "un.dll,A &amp; b"), t("Deux", r"C:\r.exe", "deux.dll"), t("Jumeau", r"C:\a\x.exe", "-j"), t("Jumeau 2", r"C:\a\x.exe", "-j")].concat();
        assert_eq!(tache_de(&x, r"c:\A\x.exe", "").as_deref(), Some(r"Dossier\Une tâche"));
        assert_eq!(tache_de(&x, r"C:\b c\y.exe", "").as_deref(), Some("Autre"));
        assert_eq!(tache_de(&x, r"C:\z.exe", ""), None);
        assert_eq!(tache_de(&x, r"C:\r.exe", "deux.dll").as_deref(), Some("Deux"), "pas la première tâche du même exe");
        assert_eq!(tache_de(&x, r"C:\r.exe", "un.dll,A  & B").as_deref(), Some("Un"));
        assert_eq!(tache_de(&x, r"C:\r.exe", "trois.dll"), None, "arguments inconnus : pas de nom");
        assert_eq!(tache_de(&x, r"C:\a\x.exe", "-j"), None, "deux tâches identiques : on ne devine pas");
        let e = |n: &str, x: &str, on| crate::startup::Entry { name: n.into(), command: x.into(), exe: crate::startup::exe_of(x), source: crate::startup::Source::UserRun, enabled: on };
        let l = [e("Discord", r#""C:\Users\x\AppData\Local\Discord\Update.exe" --processStart Discord.exe"#, true), e("Coupé", r"C:\p\q\r\s.exe", false)];
        assert_eq!(entree_demarrage(r"C:\Users\x\AppData\Local\Discord\app-1.0\Discord.exe", &l).as_deref(), Some("Discord"));
        assert_eq!(entree_demarrage(r"C:\p\q\r\s.exe", &l), None);
    }

    #[test]
    fn outils() {
        let o = |n: &str, c: &str| outil(n, Some(c), None).unwrap_or_default();
        assert_eq!(o("node.exe", r"node C:\x\node_modules\next\dist\server\lib\start-server.js"), "Next.js");
        assert_eq!(o("node.exe", r"node C:\x\node_modules\vite\bin\vite.js --port 5173"), "Vite");
        assert_eq!(o("python.exe", "python manage.py runserver"), "Django");
        assert_eq!(o("python.exe", "python -m http.server 8000"), "Python http.server");
        assert_eq!(o("node.exe", r#""C:\vite\node.exe" serveur.js"#), "Node.js", "le chemin de l'exe ne compte pas");
        assert_eq!(outil("chrome.exe", Some("chrome.exe"), None), None);
    }

    /// Projet, dépôt, branche et outil sur un faux dépôt jetable (dépôt secondaire compris).
    #[test]
    fn projet_et_branche() {
        let t = std::env::temp_dir().join(format!("lookout-origine-{}", std::process::id()));
        let web = t.join("depot").join("paquets").join("web");
        std::fs::create_dir_all(web.join("node_modules").join("vite").join("bin")).unwrap();
        std::fs::create_dir_all(t.join("depot").join(".git")).unwrap();
        std::fs::write(t.join("depot").join(".git").join("HEAD"), "ref: refs/heads/essai/ports\n").unwrap();
        std::fs::write(web.join("package.json"), r#"{"devDependencies":{"vite":"7","@sveltejs/kit":"2"}}"#).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let pr = projet_de(Some(&s(&web)), None, None).unwrap();
        assert_eq!((pr.nom.as_str(), pr.branche.as_deref()), ("web", Some("essai/ports")));
        assert_eq!(pr.depot.as_deref(), Some(s(&t.join("depot")).as_str()));
        // sans dossier de travail : le chemin du script suffit
        let cmd = format!("node \"{}\"", s(&web.join(r"node_modules\vite\bin\vite.js")));
        assert_eq!(projet_de(None, Some(&cmd), None), Some(pr.clone()));
        assert_eq!(outil("node.exe", Some(&cmd), Some(&web)).as_deref(), Some("SvelteKit"));
        // dépôt secondaire : `.git` est un fichier, commit détaché
        let sec = t.join("secondaire");
        std::fs::create_dir_all(t.join("admin")).unwrap();
        std::fs::create_dir_all(&sec).unwrap();
        std::fs::write(sec.join(".git"), "gitdir: ../admin\n").unwrap();
        std::fs::write(t.join("admin").join("HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(projet_de(Some(&s(&sec)), None, None).unwrap().branche.as_deref(), Some("0123456"));
        assert!(projet_de(Some(r"\\serveur\partage"), None, None).is_none());
        let _ = std::fs::remove_dir_all(&t);
    }
}
